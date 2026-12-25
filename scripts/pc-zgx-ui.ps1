# Runs the Luau UI tests of apps/zgx on Reina's PC, split over several zgx processes.
# Usage: ./scripts/pc-zgx-ui.ps1 [regex on test file names, such as composer]
# Exits 0 when nothing failed beyond scripts/pc-known-failures.txt.
# Waits for the PC's turn and for memory (pc-queue.ps1).
param([string]$Files = '.')
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = git rev-parse --show-toplevel
$store = 'D:\zeron-target-zgx-cli'
. $PSScriptRoot/pc-queue.ps1
Enter-PcQueue "$PWD Luau UI tests $Files"

$ram = (Get-PcMemory).Ram
(Get-Process -Id $PID).PriorityClass = 'Idle'

# The revisions an exe's zgx crates were compiled from, as their source paths in it say (RUSTFLAGS below puts them there).
function Get-ZgxRev([string]$Exe) {
  if (-not (Test-Path $Exe)) { return }
  $text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($Exe))
  [regex]::Matches($text, '(?:zgx@([0-9a-f]{40})|crates)\\zgx[\w-]*\\src\\') |
    ForEach-Object { $_.Groups[1].Success ? $_.Groups[1].Value : 'unmarked' } | Sort-Object -Unique
}

$zgx = Get-PcZgx (Get-Content "$root/apps/zgx/Cargo.toml" -Raw)
$cli = $zgx.Root
$built = @(Get-ZgxRev "$cli\bin\zgx.exe")
if (-not $built -or "$built" -eq 'unmarked') {
  # Cargo takes the zgx crates of another revision here for this one's: from 12-22 to 12-25 each new zgx.exe held the
  # first day's, while its folder and .crates.toml named the new one.
  Remove-Item "$store\release" -Recurse -Force -ea 0
  $env:CARGO_TARGET_DIR = $store
  $env:LUAU_CXXFLAGS = '-DNDEBUG'
  $env:RUSTFLAGS = "--remap-path-prefix=crates=zgx@$($zgx.Rev)"
  & "$PSScriptRoot/pc-cargo.ps1" install --force --locked --git $zgx.Git --rev $zgx.Rev zgx-script --bin zgx --features 'inspect,i18n' --root $cli
  if ($LASTEXITCODE) { exit $LASTEXITCODE }
  $built = @(Get-ZgxRev "$cli\bin\zgx.exe")
}
"[pc-zgx-ui] zgx.exe was built from zgx $($built -join ', ')"
if ("$built" -ne $zgx.Rev) {
  "[pc-zgx-ui] apps/zgx/Cargo.toml pins $($zgx.Rev): no test ran. Move $cli away and run this again"
  exit 1
}

$tests = @(Get-ChildItem "$root/apps/zgx/ui/tests" -Filter *.test.luau | Where-Object Name -match $Files |
  Sort-Object { -(Select-String -Path $_ -Pattern '^test\(').Count })
if (-not $tests) { "[pc-zgx-ui] no test file matches $Files"; exit 2 }
$count = [math]::Min([math]::Clamp([int][math]::Floor($ram / 0.8), 2, 12), $tests.Count)
$run = "$store\shards\$PID"
$clock = [Diagnostics.Stopwatch]::StartNew()
foreach ($n in 0..($count - 1)) {
  $ui = "$run\$n\ui"
  robocopy "$root/apps/zgx/ui" $ui /E /XD .zgx /XF *.test.luau /NFL /NDL /NJH /NJS /NP | Out-Null
  for ($i = $n; $i -lt $tests.Count; $i += $count) {
    # On Windows zgx names a module's state by its path with backslashes.
    $code = [regex]::Replace([IO.File]::ReadAllText($tests[$i]), '[\w./-]+\.luau(?=::)', { $args[0].Value.Replace('/', '\\') })
    [IO.File]::WriteAllText("$ui\tests\$($tests[$i].Name)", $code)
  }
}
do {
  $short = $false
  $shards = foreach ($n in 0..($count - 1)) {
    Start-Process "$cli\bin\zgx.exe" 'test ui' -WorkingDirectory "$run\$n" -PassThru -WindowStyle Hidden `
      -RedirectStandardOutput "$run\$n.out" -RedirectStandardError "$run\$n.err"
  }
  $shards | ForEach-Object { $null = $_.Handle }
  # A run in its own lane gives way to the engine build beside it, as the small lane does in pc-cargo.ps1.
  while (-not $short -and ($shards | Where-Object { -not $_.HasExited })) {
    Start-Sleep -Milliseconds 500
    $memory = Get-PcMemory
    $short = $global:ZeronPcLane -eq 'ui' -and ($memory.Commit -lt 3 -or $memory.Ram -lt 1)
  }
  if ($short) {
    $shards | Stop-Process -Force -ea 0
    $shards | Wait-Process -ea 0
    '[pc-zgx-ui] stopped: the build beside it needs the memory. Starts again when there is room'
    do { Start-Sleep 5; $memory = Get-PcMemory } until ($memory.Commit -ge 10 -and $memory.Ram -ge 5)
  }
} while ($short)

$lines = Get-ChildItem $run -File | Get-Content
$ok = @($lines -match '^ok ').Count
$known = @(Get-Content "$PSScriptRoot/pc-known-failures.txt" -Encoding utf8) -match '^luau: ' -replace '^luau: '
$fail = [Collections.Generic.List[object]]::new()
foreach ($line in $lines) {
  if ($line -match '^FAIL (.*) \([^()]*\)$') { $fail.Add(@{ Name = $Matches[1]; Text = @($line) }) }
  elseif ($line -match '^\s' -and $fail.Count) { $fail[-1].Text += $line }
}
$new = @($fail | Where-Object { $_.Name -notin $known })
$crashed = @(0..($count - 1) | Where-Object { $shards[$_].ExitCode -and -not (Select-String -Path "$run\$_.out", "$run\$_.err" -Pattern '^FAIL ' -Quiet) })
$new | ForEach-Object { $_.Text }
foreach ($n in $crashed) { "[pc-zgx-ui] process $n exited $($shards[$n].ExitCode) without a failed test:"; Get-Content "$run\$n.err" -Tail 8 }
Remove-Item $run -Recurse -Force
'[pc-zgx-ui] {0} files: {1} ok, {2} new failures, {3} known; {4} processes, {5:N0} s' -f $tests.Count, $ok, $new.Count, ($fail.Count - $new.Count), $count, $clock.Elapsed.TotalSeconds
exit [int]($new.Count -gt 0 -or $crashed.Count -gt 0 -or $ok -eq 0)

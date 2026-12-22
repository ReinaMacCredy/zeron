# Runs the Luau UI tests of apps/zgx on Reina's PC, split over several zgx processes.
# Usage: ./scripts/pc-zgx-ui.ps1 [regex on test file names, such as composer]
# Exits 0 when nothing failed beyond scripts/pc-known-failures.txt.
# Exits 75 without starting when the PC is short of memory.
param([string]$Files = '.')
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = Split-Path $PSScriptRoot
$store = 'D:\zeron-target-zgx-cli'

$ram = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB
if ($ram -lt 4) { '[pc-zgx-ui] PC busy: {0:N1} GB memory free' -f $ram; exit 75 }
(Get-Process -Id $PID).PriorityClass = 'Idle'

$rev = [regex]::Match((Get-Content "$root/apps/zgx/Cargo.toml" -Raw), '(?m)^zgx = .*git = "([^"]+)", rev = "([0-9a-f]+)"')
$cli = "$store\$($rev.Groups[2].Value)"
if (-not (Test-Path "$cli\bin\zgx.exe")) {
  $env:CARGO_TARGET_DIR = $store
  $env:LUAU_CXXFLAGS = '-DNDEBUG'
  & "$PSScriptRoot/pc-cargo.ps1" install --locked --git $rev.Groups[1].Value --rev $rev.Groups[2].Value zgx-script --bin zgx --features 'inspect,i18n' --root $cli
  if ($LASTEXITCODE) { exit $LASTEXITCODE }
}

$tests = @(Get-ChildItem "$root/apps/zgx/ui/tests" -Filter *.test.luau | Where-Object Name -match $Files |
  Sort-Object { -(Select-String -Path $_ -Pattern '^test\(').Count })
if (-not $tests) { "[pc-zgx-ui] no test file matches $Files"; exit 2 }
$count = [math]::Min([math]::Clamp([int][math]::Floor($ram / 0.8), 2, 12), $tests.Count)
$run = "$store\shards\$PID"
$clock = [Diagnostics.Stopwatch]::StartNew()
$shards = foreach ($n in 0..($count - 1)) {
  $ui = "$run\$n\ui"
  robocopy "$root/apps/zgx/ui" $ui /E /XD .zgx /XF *.test.luau /NFL /NDL /NJH /NJS /NP | Out-Null
  for ($i = $n; $i -lt $tests.Count; $i += $count) {
    # On Windows zgx names a module's state by its path with backslashes.
    $code = [regex]::Replace([IO.File]::ReadAllText($tests[$i]), '[\w./-]+\.luau(?=::)', { $args[0].Value.Replace('/', '\\') })
    [IO.File]::WriteAllText("$ui\tests\$($tests[$i].Name)", $code)
  }
  Start-Process "$cli\bin\zgx.exe" 'test ui' -WorkingDirectory "$run\$n" -PassThru -WindowStyle Hidden `
    -RedirectStandardOutput "$run\$n.out" -RedirectStandardError "$run\$n.err"
}
$shards | ForEach-Object { $null = $_.Handle }
$shards | Wait-Process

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

# Runs cargo on Reina's PC for a chat on the Mac, through Zeron's run_on_device.
# Usage: ./scripts/pc-cargo.ps1 test -p zeron-engine --lib model_catalogs
# Quote a bare separator, which PowerShell eats otherwise: ... --lib '--' --skip slow
# Waits for the PC's turn and for memory (pc-queue.ps1). Exits 75 when the disk is short.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

. $PSScriptRoot/pc-queue.ps1
Enter-PcQueue "$PWD cargo $($args -join ' ')"

if (-not $env:CARGO_TARGET_DIR) {
  # Checkouts share a few build folders, and cargo names their crates alike: one another checkout built last
  # looks fresh here. So a folder that changes hands has this checkout's crates touched, and they build again.
  $root = git rev-parse --show-toplevel
  $slots = (Split-Path $PWD -Leaf) -eq 'zgx' ? @('target-zgx') : @('target-1', 'target-2')
  $slots = $slots | ForEach-Object { New-Item "D:\zeron-pc\$_" -ItemType Directory -Force } |
    Select-Object FullName, @{ n = 'Owner'; e = { Get-Content "$($_.FullName)\.checkout" -ea 0 } }, @{ n = 'Used'; e = { (Get-Item "$($_.FullName)\.checkout" -ea 0).LastWriteTime } }
  $slot = @($slots | Where-Object Owner -eq $root) + @($slots | Sort-Object Used) | Select-Object -First 1
  if ($slot.Owner -ne $root) {
    git -C $root ls-files '*.rs' | Where-Object { $_ -match '(^|/)(build|src/(lib|main)|src/bin/[^/]+)\.rs$' } |
      ForEach-Object { (Get-Item "$root/$_").LastWriteTime = Get-Date }
  }
  Set-Content "$($slot.FullName)\.checkout" $root
  $env:CARGO_TARGET_DIR = $slot.FullName
}
$ram = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB
$drive = (Split-Path $env:CARGO_TARGET_DIR -Qualifier).TrimEnd(':')
if ((Get-PSDrive $drive).Free / 1GB -lt 30) { Remove-Item D:\zeron-pc\target-*\debug\incremental -Recurse -Force -ea 0 }
$disk = (Get-PSDrive $drive).Free / 1GB
if ($disk -lt 20) {
  '[pc-cargo] the PC has only {0:N0} GB of disk free' -f $disk
  exit 75
}

# Idle priority is inherited by rustc, so a game or another chat there keeps its frame rate.
(Get-Process -Id $PID).PriorityClass = 'Idle'
$env:CARGO_BUILD_JOBS = [math]::Clamp([int][math]::Floor($ram / 1.5), 2, 14)
# Debug engine tests overflow the 2 MiB default thread stack on Windows.
$env:RUST_MIN_STACK = '16777216'
'[pc-cargo] {0:N1} GB free, {1} jobs: cargo {2}' -f $ram, $env:CARGO_BUILD_JOBS, ($args -join ' ')
$clock = [Diagnostics.Stopwatch]::StartNew()
cargo @args | Tee-Object -Variable out
$code = $LASTEXITCODE
$failed = @(@($out) -match '^test .* \.\.\. FAILED$' -replace '^test (.*) \.\.\. FAILED$', '$1' | Sort-Object -Unique)
if ($failed) {
  $known = @(Get-Content "$PSScriptRoot/pc-known-failures.txt") -replace '^(engine|zgx): '
  # zgx on Windows names a state by its path with backslashes, so a Rust test that asks for one by name fails.
  foreach ($line in $out) {
    if ($line -match '^---- (.*) stdout ----$') { $test = $Matches[1] }
    elseif ($line -match 'no state named `[^`]*/') { $known += $test }
  }
  $new = @($failed | Where-Object { $_ -notin $known })
  "[pc-cargo] $($failed.Count) failed tests, $($failed.Count - $new.Count) of them always fail on this PC"
  $new | ForEach-Object { "[pc-cargo] new failure: $_" }
}
'[pc-cargo] exit {0} after {1:N0} s' -f $code, $clock.Elapsed.TotalSeconds
exit $code

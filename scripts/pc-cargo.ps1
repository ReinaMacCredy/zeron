# Runs cargo on Reina's PC for a chat on the Mac, through Zeron's run_on_device.
# Usage: ./scripts/pc-cargo.ps1 test -p zeron-engine --lib model_catalogs
# Quote a bare separator, which PowerShell eats otherwise: ... --lib '--' --skip slow
# Exits 75 without starting cargo when the PC is short of memory or disk.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

if (-not $env:CARGO_TARGET_DIR) {
  $env:CARGO_TARGET_DIR = 'D:\zeron-target' + ((Split-Path $PWD -Leaf) -eq 'zgx' ? '-zgx' : '')
}
$ram = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB
$disk = (Get-PSDrive (Split-Path $env:CARGO_TARGET_DIR -Qualifier).TrimEnd(':')).Free / 1GB
if ($ram -lt 4 -or $disk -lt 25) {
  '[pc-cargo] PC busy: {0:N1} GB memory and {1:N0} GB disk free' -f $ram, $disk
  exit 75
}

# Idle priority is inherited by rustc, so a game or another chat there keeps its frame rate.
(Get-Process -Id $PID).PriorityClass = 'Idle'
$env:CARGO_BUILD_JOBS = [math]::Clamp([int][math]::Floor($ram / 1.5), 2, 14)
# Debug engine tests overflow the 2 MiB default thread stack on Windows.
$env:RUST_MIN_STACK = '16777216'
'[pc-cargo] {0:N1} GB free, {1} jobs: cargo {2}' -f $ram, $env:CARGO_BUILD_JOBS, ($args -join ' ')
$clock = [Diagnostics.Stopwatch]::StartNew()
cargo @args
$code = $LASTEXITCODE
'[pc-cargo] exit {0} after {1:N0} s' -f $code, $clock.Elapsed.TotalSeconds
exit $code

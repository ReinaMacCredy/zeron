# Runs cargo on Reina's PC for a chat on the Mac, through Zeron's run_on_device.
# Usage: ./scripts/pc-cargo.ps1 test -p zeron-engine --lib model_catalogs
# Quote a bare separator, which PowerShell eats otherwise: ... --lib '--' --skip slow
# Waits for the PC's turn and for memory (pc-queue.ps1). Exits 75 when the disk is short, and 0 when
# --no-fail-fast ran every test and nothing failed beyond scripts/pc-known-failures.txt.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

. $PSScriptRoot/pc-queue.ps1
Enter-PcQueue "$PWD cargo $($args -join ' ')"

# Build folders only grow. With little room left the caches go first, then whole folders, the largest first. The
# other lane's folders only while nothing runs there: its lock, held here, keeps the next job out meanwhile.
$small = $global:ZeronPcLane -eq 'small'
$room = { (Get-PSDrive D).Free / 1GB -ge 35 }
if (-not (& $room)) {
  $folders = @($small ? 'D:\zeron-pc\small' : 'D:\zeron-pc\target-*')
  $hold = try { [IO.File]::Open(($small ? 'D:\zeron-pc\turn.lock' : 'D:\zeron-pc\turn-small.lock'), 'OpenOrCreate', 'ReadWrite', 'ReadWrite') } catch { }
  if ($hold) { $folders += $small ? 'D:\zeron-pc\target-*' : 'D:\zeron-pc\small' }
  $folders = @(Get-Item $folders -ea 0)
  $folders | ForEach-Object { Remove-Item "$_\debug\incremental", "$_\debug\examples" -Recurse -Force -ea 0 }
  $folders |
    Sort-Object { -(Get-ChildItem $_ -Recurse -File -Force -ea 0 | Measure-Object Length -Sum).Sum } |
    ForEach-Object { if (-not (& $room)) { "[pc-cargo] D: is short of space: emptied $_"; Remove-Item $_ -Recurse -Force -ea 0 } }
  if ($hold) { $hold.Dispose() }
}

if (-not $env:CARGO_TARGET_DIR) {
  # Checkouts share a build folder, and cargo names their crates alike: one another checkout built last looks
  # fresh here. So a folder that changes hands has this checkout's crates touched, and they build again.
  $root = git rev-parse --show-toplevel
  $env:CARGO_TARGET_DIR = 'D:\zeron-pc\' + ((Split-Path $PWD -Leaf) -eq 'zgx' ? 'target-zgx' : $small ? 'small' : 'target-1')
  $null = New-Item $env:CARGO_TARGET_DIR -ItemType Directory -Force
  $owner = "$env:CARGO_TARGET_DIR\.checkout"
  if ((Get-Content $owner -ea 0) -ne $root) {
    git -C $root ls-files '*.rs' | Where-Object { $_ -match '(^|/)(build|src/(lib|main)|src/bin/[^/]+)\.rs$' } |
      ForEach-Object { (Get-Item "$root/$_").LastWriteTime = Get-Date }
  }
  Set-Content $owner $root
  if ($env:CARGO_TARGET_DIR -eq 'D:\zeron-pc\target-1') {
    # Most engine builds follow another checkout's, and those took 195 to 257 s this way against 355 to 446 s; an edit
    # built again in the same checkout takes 193 s against 104 s (2026-12-25). It also spares the disk.
    $env:CARGO_INCREMENTAL = '0'
    $rustc = 'D:\zeron-pc\pc-rustc-{0}.exe' -f (Get-FileHash "$PSScriptRoot/pc-rustc.rs").Hash.Substring(0, 8)
    if (-not (Test-Path $rustc)) { rustc -O "$PSScriptRoot/pc-rustc.rs" -o $rustc }
    if (Test-Path $rustc) { $env:RUSTC_WORKSPACE_WRAPPER = $rustc }
  }
}
$memory = Get-PcMemory
$ram = $memory.Ram
# What Windows can still promise, page file included: rustc and link fail with os error 1455 when it runs out,
# often long before the memory itself does.
$commit = $memory.Commit
$disk = (Get-PSDrive (Split-Path $env:CARGO_TARGET_DIR -Qualifier).TrimEnd(':')).Free / 1GB
if ($disk -lt 20) {
  '[pc-cargo] the PC has only {0:N0} GB of disk free' -f $disk
  exit 75
}

# Idle priority is inherited by rustc, so a game or another chat there keeps its frame rate.
(Get-Process -Id $PID).PriorityClass = 'Idle'
$env:CARGO_BUILD_JOBS = [math]::Clamp([int][math]::Floor([math]::Min($ram / 1.5, $commit / 3.5)), 2, $small ? 4 : 14)
# Debug engine tests overflow the 2 MiB default thread stack on Windows.
$env:RUST_MIN_STACK = '16777216'
'[pc-cargo] {0:N1} GB memory free, {1:N1} with the page file, {2} jobs: cargo {3}' -f $ram, $commit, $env:CARGO_BUILD_JOBS, ($args -join ' ')
$clock = [Diagnostics.Stopwatch]::StartNew()
# The small lane gives way: an engine build beside it grows for minutes, and what runs out of memory fails.
$short = [hashtable]::Synchronized(@{})
if ($small) {
  $null = Start-ThreadJob {
    . "$using:PSScriptRoot/pc-queue.ps1"
    $short = $using:short
    while ($true) {
      $memory = Get-PcMemory
      if ($memory.Commit -lt 3 -or $memory.Ram -lt 1) {
        $short.Now = $true
        Get-Process | Where-Object { $_.Name -ne 'conhost' -and $_.Parent.Id -eq $using:PID } | ForEach-Object { taskkill /f /t /pid $_.Id }
      }
      Start-Sleep 1
    }
  }
}
do {
  $short.Now = $false
  cargo @args | Tee-Object -Variable out
  $code = $LASTEXITCODE
  if ($short.Now -and $code) {
    '[pc-cargo] stopped: the engine build beside it needs the memory. Starts again when there is room'
    do { Start-Sleep 5; $memory = Get-PcMemory } until ($memory.Commit -ge 10 -and $memory.Ram -ge 5)
  }
} while ($short.Now -and $code)
$failed = @(@($out) -match '^test .* \.\.\. FAILED$' -replace '^test (.*) \.\.\. FAILED$', '$1' | Sort-Object -Unique)
if ($failed) {
  $known = @(Get-Content "$PSScriptRoot/pc-known-failures.txt") -replace '^(engine|harness|mcp|zgx): '
  # zgx on Windows names a state by its path with backslashes, so a Rust test that asks for one by name fails.
  foreach ($line in $out) {
    if ($line -match '^---- (.*) stdout ----$') { $test = $Matches[1] }
    elseif ($line -match 'no state named `[^`]*/') { $known += $test }
  }
  $new = @($failed | Where-Object { $_ -notin $known })
  "[pc-cargo] $($failed.Count) failed tests, $($failed.Count - $new.Count) of them always fail on this PC"
  $new | ForEach-Object { "[pc-cargo] new failure: $_" }
  # Nothing new is a pass, but only when every test ran to its result and each one the results count is a known one:
  # a crashed file prints no result, and --nocapture can break the line that names a failed test.
  $results = @($out -match '^test result: ')
  $counted = ($results | ForEach-Object { if ($_ -match '; (\d+) failed;') { [int]$Matches[1] } } | Measure-Object -Sum).Sum
  $named = @($out -match '^test .* \.\.\. FAILED$').Count
  if ($code -eq 101 -and -not $new -and $args -contains '--no-fail-fast' -and
    $results.Count -eq @($out -match '^running \d+ tests?$').Count -and $counted -eq $named) {
    '[pc-cargo] nothing new failed: counts as a pass'
    $code = 0
  }
}
'[pc-cargo] exit {0} after {1:N0} s' -f $code, $clock.Elapsed.TotalSeconds
exit $code

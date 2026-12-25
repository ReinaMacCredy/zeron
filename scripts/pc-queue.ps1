# One heavy job at a time on Reina's PC, and beside it one small one (Get-PcLane) and one short UI run
# (Get-PcUiLane), each kind in a line of its own.
# Dot-source, then call Enter-PcQueue: it waits for the turn, then for memory. A ticket is a file its process
# holds open; one nobody holds was left by a process that was killed, and whoever waits behind it deletes it. The
# line is the tickets' names in order: first come first served, but the merge gate ("batch") goes first, and a
# checkout's job goes behind its last one, if that came within the hour: a job that follows another checkout's
# builds nearly everything again. A command stopped while it waited keeps its place when the same one comes from
# the same checkout within 15 min: its place stays in came\. One sent again because its connection broke says
# when it first came (-Since).
# None of the others waits for the gate past 60 min: one that has goes before it, the oldest first, and the gate
# has the turn after it, so the gate still moves. Such a ticket has "_" after its place. One with "-" came before
# this rule and still yields to the gate, so the gate does not yield to it: neither would move.
function Test-PcTicket([string]$Path) {
  try {
    [IO.File]::Open($Path, 'Open', 'Read', 'None').Dispose()
    [IO.File]::Delete($Path)
    return $false
  } catch { return (Test-Path $Path) }
}

# Free memory in GB, and what Windows can still promise, page file included. Not through Get-CimInstance: forty
# waiting jobs asking it every two seconds made each answer take a minute, and the PC stood idle between turns.
Add-Type -Namespace ZeronPc -Name Memory -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct Status { public uint Length, Load; public ulong Total, Free, CommitTotal, CommitFree, VirtualTotal, VirtualFree, Extended; }
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool GlobalMemoryStatusEx(ref Status status);
'@
function Get-PcMemory {
  $status = [ZeronPc.Memory+Status]::new()
  $status.Length = [Runtime.InteropServices.Marshal]::SizeOf($status)
  if (-not [ZeronPc.Memory]::GlobalMemoryStatusEx([ref]$status)) { throw [ComponentModel.Win32Exception]::new() }
  @{ Ram = $status.Free / 1GB; Commit = $status.CommitFree / 1GB }
}

# 'small' for a job that only names crates that do not need zeron-engine: one rustc of that takes 10 GB, so two
# such jobs never fit, but a small one does. Everything else, apps/zgx included, is ''.
function Get-PcLane([string]$Dir, [string[]]$Command) {
  $end = [array]::IndexOf($Command, '--')
  $own = @($end -lt 0 ? $Command : $Command[0..($end - 1)])
  $crates = @(for ($i = 0; $i -lt $own.Count; $i++) {
    if ($own[$i] -in '-p', '--package') { $own[$i + 1] } elseif ($own[$i] -match '^(?:-p|--package=)(.+)') { $Matches[1] }
  })
  if ($Dir -ne './' -or $own[0] -ne 'cargo' -or -not $crates -or $own -match '^--(workspace|all|manifest-path.*)$') { return '' }
  @($crates -match '^zeron(-engine)?(@|$)|[*?#/\[]') ? '' : 'small'
}

# The zgx that apps/zgx/Cargo.toml pins, and where its UI test runner is installed.
function Get-PcZgx([string]$Manifest) {
  $pin = [regex]::Match($Manifest, '(?m)^zgx = .*git = "([^"]+)", rev = "([0-9a-f]+)"')
  @{ Git = $pin.Groups[1].Value; Rev = $pin.Groups[2].Value; Root = "D:\zeron-target-zgx-cli\$($pin.Groups[2].Value)" }
}

# 'ui' for a run of at most 4 Luau test files whose zgx is installed: it compiles nothing and takes about a
# minute, and in the engine's line it waited up to an hour for that.
function Get-PcUiLane([string]$Repo, [string]$Snap, [string]$Files) {
  $tests = @(git -C $Repo ls-tree --name-only "${Snap}:apps/zgx/ui/tests" | Where-Object { $_ -like '*.test.luau' -and $_ -match $Files })
  $zgx = Get-PcZgx ((git -C $Repo show "${Snap}:apps/zgx/Cargo.toml") -join "`n")
  $tests.Count -in 1..4 -and $zgx.Rev -and (Test-Path "$($zgx.Root)\bin\zgx.exe") ? 'ui' : ''
}

# The ticket whose turn is next. $Past is the file that says a job past the limit went last.
function Get-PcFirst([string]$Line, [string]$Past) {
  $limit = [DateTime]::UtcNow.Ticks - 60 * [TimeSpan]::TicksPerMinute
  $late = Test-Path $Past
  [IO.Directory]::GetFiles($Line) | Sort-Object {
    $name = [IO.Path]::GetFileName($_)
    $class = if ($name -match '^\d+.\d+-batch$') { 2 }
      elseif ($name[19] -eq '_' -and [long]$name.Substring(0, 19) -le $limit) { $late ? 3 : 1 }
      else { 4 }
    "$class$name"
  } | Select-Object -First 1
}

function Enter-PcQueue([string]$What, [string]$Checkout, [string]$Lane, [long]$Since) {
  if ($global:ZeronPcTurn) { return }
  $global:ZeronPcLane = $Lane
  $path = $Lane ? "D:\zeron-pc\turn-$Lane.lock" : 'D:\zeron-pc\turn.lock'
  $line = New-Item ($Lane ? "D:\zeron-pc\line-$Lane" : 'D:\zeron-pc\line') -ItemType Directory -Force
  $past = $Lane ? "D:\zeron-pc\past-limit-$Lane" : 'D:\zeron-pc\past-limit'
  $place = $Since ? [DateTimeOffset]::FromUnixTimeSeconds($Since).UtcTicks : [DateTime]::UtcNow.Ticks
  if ($Checkout -eq 'batch') { $place -= 100000000000000000 }
  elseif ($Checkout -and -not $Since) {
    $last = [IO.Directory]::GetFiles($line) | Where-Object { $_ -match "\\\d+[-_]\d+-$([regex]::Escape($Checkout))$" -and (Test-PcTicket $_) } | Sort-Object | Select-Object -Last 1
    $after = $last ? [long][IO.Path]::GetFileName($last).Substring(0, 19) : 0
    if ($after -gt $place - [TimeSpan]::TicksPerHour) { $place = $after + 1 }
  }
  $came = $null
  if ($Checkout) {
    $key = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($What))).Substring(0, 16)
    $came = "$(New-Item D:\zeron-pc\came -ItemType Directory -Force)\$Checkout-$key"
    if ((Test-Path $came) -and (Get-Item $came).LastWriteTime -gt (Get-Date).AddMinutes(-15)) { $place = [math]::Min($place, [long](Get-Content $came)) }
    Set-Content $came $place
  }
  $name = '{0:d19}_{1}-{2}' -f $place, $PID, $Checkout
  $global:ZeronPcTicket = [IO.FileStream]::new("$line\$name", 'CreateNew', 'Write', 'Read, Delete', 1, 'DeleteOnClose')
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $next = 5
  while ($true) {
    $first = Get-PcFirst $line $past
    if ($first -ne "$line\$name") {
      if (-not (Test-PcTicket $first)) { continue }
    } elseif (-not $global:ZeronPcTurn) {
      try {
        $global:ZeronPcTurn = [IO.File]::Open($path, 'OpenOrCreate', 'ReadWrite', 'Read')
        $bytes = [Text.Encoding]::UTF8.GetBytes($What)
        $global:ZeronPcTurn.SetLength(0)
        $global:ZeronPcTurn.Write($bytes)
        $global:ZeronPcTurn.Flush()
        if ($Checkout -ne 'batch' -and $place -le [DateTime]::UtcNow.Ticks - 60 * [TimeSpan]::TicksPerMinute) { [IO.File]::WriteAllText($past, '') }
        else { [IO.File]::Delete($past) }
      } catch [IO.IOException] { }
    }
    $memory = Get-PcMemory
    $ram = [math]::Min($memory.Ram, $memory.Commit / 2)
    if ($global:ZeronPcTurn -and $ram -ge 4) { if ($came) { Remove-Item $came -ea 0 }; break }
    if ($clock.Elapsed.TotalSeconds -ge $next) {
      $why = if ($global:ZeronPcTurn) { 'memory, {0:N1} GB free' -f $ram } else {
        $file = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
        $reader = [IO.StreamReader]::new($file)
        "its turn, after: $($reader.ReadToEnd())"
        $reader.Dispose()
      }
      '[pc] {0:N0} min, waiting for {1}' -f $clock.Elapsed.TotalMinutes, $why | Out-Host
      if ($came) { Set-Content $came $place }
      $next = $clock.Elapsed.TotalSeconds + 120
    }
    Start-Sleep 2
  }
}

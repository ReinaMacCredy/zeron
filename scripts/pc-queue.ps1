# One heavy job at a time on Reina's PC. Dot-source, then call Enter-PcQueue: it waits for the turn, then for
# memory. A ticket is a file its process holds open; one nobody holds was left by a process that was killed,
# and whoever waits behind it deletes it. The line is the tickets' names in order: first come first served, but
# the merge gate ("batch") goes first, and a checkout's job goes behind its last one, if that came within the
# hour: a job that follows another checkout's builds nearly everything again.
function Test-PcTicket([string]$Path) {
  try {
    [IO.File]::Open($Path, 'Open', 'Read', 'None').Dispose()
    [IO.File]::Delete($Path)
    return $false
  } catch { return (Test-Path $Path) }
}

function Enter-PcQueue([string]$What, [string]$Checkout) {
  if ($global:ZeronPcTurn) { return }
  $path = 'D:\zeron-pc\turn.lock'
  $line = New-Item D:\zeron-pc\line -ItemType Directory -Force
  $place = [DateTime]::UtcNow.Ticks
  if ($Checkout -eq 'batch') { $place -= 100000000000000000 }
  elseif ($Checkout) {
    $last = [IO.Directory]::GetFiles($line) | Where-Object { $_ -match "\\\d+-\d+-$([regex]::Escape($Checkout))$" -and (Test-PcTicket $_) } | Sort-Object | Select-Object -Last 1
    $after = $last ? [long][IO.Path]::GetFileName($last).Split('-')[0] : 0
    if ($after -gt $place - [TimeSpan]::TicksPerHour) { $place = $after + 1 }
  }
  $name = '{0:d19}-{1}-{2}' -f $place, $PID, $Checkout
  $global:ZeronPcTicket = [IO.FileStream]::new("$line\$name", 'CreateNew', 'Write', 'Read, Delete', 1, 'DeleteOnClose')
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $next = 5
  while ($true) {
    $first = @([IO.Directory]::GetFiles($line) | Sort-Object)[0]
    if ($first -ne "$line\$name") {
      if (-not (Test-PcTicket $first)) { continue }
    } elseif (-not $global:ZeronPcTurn) {
      try {
        $global:ZeronPcTurn = [IO.File]::Open($path, 'OpenOrCreate', 'ReadWrite', 'Read')
        $bytes = [Text.Encoding]::UTF8.GetBytes($What)
        $global:ZeronPcTurn.SetLength(0)
        $global:ZeronPcTurn.Write($bytes)
        $global:ZeronPcTurn.Flush()
      } catch [IO.IOException] { }
    }
    $memory = Get-CimInstance Win32_OperatingSystem
    $ram = [math]::Min($memory.FreePhysicalMemory, $memory.FreeVirtualMemory / 2) / 1MB
    if ($global:ZeronPcTurn -and $ram -ge 4) { break }
    if ($clock.Elapsed.TotalSeconds -ge $next) {
      $why = if ($global:ZeronPcTurn) { 'memory, {0:N1} GB free' -f $ram } else {
        $file = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
        $reader = [IO.StreamReader]::new($file)
        "its turn, after: $($reader.ReadToEnd())"
        $reader.Dispose()
      }
      '[pc] {0:N0} min, waiting for {1}' -f $clock.Elapsed.TotalMinutes, $why | Out-Host
      $next = $clock.Elapsed.TotalSeconds + 120
    }
    Start-Sleep 2
  }
}

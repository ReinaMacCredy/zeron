# One heavy job at a time on Reina's PC, first come first served. Dot-source, then call Enter-PcQueue: it waits
# for the turn, then for memory. A ticket is a file its process holds open; one nobody holds was left by a
# process that was killed, and whoever waits behind it deletes it.
function Enter-PcQueue([string]$What) {
  if ($global:ZeronPcTurn) { return }
  $path = 'D:\zeron-pc\turn.lock'
  $line = New-Item D:\zeron-pc\line -ItemType Directory -Force
  $name = '{0:d19}-{1}' -f [DateTime]::UtcNow.Ticks, $PID
  $global:ZeronPcTicket = [IO.FileStream]::new("$line\$name", 'CreateNew', 'Write', 'Read, Delete', 1, 'DeleteOnClose')
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $next = 5
  while ($true) {
    $first = @([IO.Directory]::GetFiles($line) | Sort-Object)[0]
    if ($first -ne "$line\$name") {
      try {
        [IO.File]::Open($first, 'Open', 'Read', 'None').Dispose()
        [IO.File]::Delete($first)
        continue
      } catch { }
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

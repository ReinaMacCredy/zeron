# One heavy job at a time on Reina's PC. Dot-source, then call Enter-PcQueue: it waits for the turn, then for
# memory, and the turn ends with the process.
function Enter-PcQueue([string]$What) {
  if ($global:ZeronPcTurn) { return }
  $path = 'D:\zeron-pc\turn.lock'
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $next = 5
  while ($true) {
    if (-not $global:ZeronPcTurn) {
      try {
        $global:ZeronPcTurn = [IO.File]::Open($path, 'OpenOrCreate', 'ReadWrite', 'Read')
        $bytes = [Text.Encoding]::UTF8.GetBytes($What)
        $global:ZeronPcTurn.SetLength(0)
        $global:ZeronPcTurn.Write($bytes)
        $global:ZeronPcTurn.Flush()
      } catch [IO.IOException] { }
    }
    $ram = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB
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

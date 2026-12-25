# The PC's half of scripts/pc-run.sh: puts the snapshot in this checkout's folder and runs the command there.
# -Since and -Before come with a job sent again after its connection broke: when it first came, and its last try.
param([string]$Slug, [string]$Snap, [string]$Dir, [string]$Args64, [long]$Since, [string]$Before)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
[Console]::OutputEncoding = [Text.Encoding]::UTF8
# A command stopped on the Mac takes its ssh with it. Windows leaves this process running, in its place in the
# line, so it watches for that itself.
$watch = @{ Ssh = (Get-Process -Id $PID).Parent.Parent.Id; Me = $PID }
$null = Start-ThreadJob { while (Get-Process -Id ($using:watch).Ssh -ea 0) { Start-Sleep 3 }; taskkill /f /t /pid ($using:watch).Me }
. $PSScriptRoot/pc-queue.ps1
Set-Content "$PSScriptRoot/pid" $PID
# The last try may still run, when only the network broke and Windows has not noticed.
$old = $Before ? (Get-Item "D:\zeron-pc\in\$Before\pid" -ea 0) : $null
if ($old) {
  $process = Get-Process -Id (Get-Content $old) -ea 0
  if ($process.Name -eq 'pwsh' -and $process.StartTime -lt $old.LastWriteTime) { taskkill /f /t /pid $process.Id | Out-Null }
}
$repo = 'D:\zeron-pc\repo.git'
$argv = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($Args64)).TrimEnd([char]0).Split([char]0)

if (-not (Test-Path $repo)) {
  git init -q --bare $repo
  foreach ($pair in 'core.autocrlf=false', 'core.longpaths=true', 'gc.auto=0') { git -C $repo config $pair.Split('=')[0] $pair.Split('=')[1] }
}
if (Test-Path "$PSScriptRoot/snap.bundle") {
  git -C $repo fetch -q "$PSScriptRoot/snap.bundle" "+refs/zeron-pc-out/*:refs/in/$Slug/*"
  if ($LASTEXITCODE) { exit 90 }
  Remove-Item "$PSScriptRoot/snap.bundle"
}
git -C $repo cat-file -e "$Snap^{tree}" 2>$null
if ($LASTEXITCODE) { exit 90 }
git -C $repo update-ref "refs/snap/$Slug" $Snap
git -C $repo for-each-ref --format='delete %(refname)' "refs/in/$Slug" | git -C $repo update-ref --stdin

$lane = $argv[0] -eq 'ui' ? (Get-PcUiLane $repo $Snap ($argv[1] ? $argv[1] : '.')) : (Get-PcLane $Dir $argv)
# (A checkout may have a job in each lane at once, of different files.)
$tree = $lane ? "D:\zeron-pc\wt-$lane\$Slug" : "D:\zeron-pc\wt\$Slug"
Enter-PcQueue "$Slug $($argv -join ' ')" $Slug $lane $Since
if (-not (Test-Path "$tree\.git")) {
  git -C $repo worktree prune
  git -C $repo worktree add -q -f --detach $tree $Snap
}
git -C $tree checkout -q -f --detach $Snap
if ($LASTEXITCODE) { exit $LASTEXITCODE }
git -C $tree clean -fdq
(Get-Item $tree).LastWriteTime = Get-Date
Set-Location "$tree/$Dir"

$rest = @($argv | Select-Object -Skip 1)
$script = if ($argv[0] -eq 'ui') { 'pc-zgx-ui.ps1' } else { 'pc-cargo.ps1' }
& "$PSScriptRoot/$script" @rest
$code = $LASTEXITCODE
$left = @(git -C $tree status --porcelain)
if ($left) { "[pc] files the command changed, left on the PC in ${tree}:"; $left | Select-Object -First 10 }

Set-Location D:\
Get-ChildItem D:\zeron-pc\wt, D:\zeron-pc\wt-small, D:\zeron-pc\wt-ui -Directory -ea 0 | Where-Object LastWriteTime -lt (Get-Date).AddDays(-3) | Remove-Item -Recurse -Force
Get-ChildItem D:\zeron-pc\in -Directory | Where-Object LastWriteTime -lt (Get-Date).AddDays(-1) | Remove-Item -Recurse -Force
Get-ChildItem D:\zeron-pc\came -File -ea 0 | Where-Object LastWriteTime -lt (Get-Date).AddDays(-1) | Remove-Item -Force
Remove-Item $PSScriptRoot -Recurse -Force
exit $code

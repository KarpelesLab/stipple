# mediasession's System Media Transport Controls, as another app sees them:
# WinRT's GlobalSystemMediaTransportControlsSessionManager (what the volume
# flyout and the lock screen read), from Windows PowerShell 5.1, whose
# WindowsRuntime projection reaches it.
#
#   powershell -File .github\scripts\media-session-windows.ps1 -Exe target\release\examples\mediasession.exe -Out visual_output
#
# Starts the app (playing, for 60 seconds), then checks:
# - a session shows the app's title, artist and album, playing, with a
#   timeline 228 seconds long;
# - TryTogglePlayPauseAsync, TrySkipNextAsync and
#   TryChangePlaybackPositionAsync reach the app as Pause (the toggle of a
#   playing session), Next and SeekTo(30s) (its log), and the session then
#   shows the second title and paused.
# Each failed check is an ::error:: line; exits 1 if any failed.
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [string]$Out = "visual_output"
)

$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$log = Join-Path $Out "mediasession-windows.log"
$err = Join-Path $Out "mediasession-windows-err.log"
$script:failed = 0

function Check([string]$what, [bool]$ok, [string]$detail = "") {
  if ($ok) { Write-Host "ok: $what" }
  else {
    Write-Host "::error::media session (Windows): $what $detail"
    $script:failed++
  }
}

# Awaiting a WinRT IAsyncOperation<T> from PowerShell: AsTask, then Wait.
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
  $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and
  $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
} | Select-Object -First 1
function Await($op, [Type]$type) {
  $task = $asTask.MakeGenericMethod($type).Invoke($null, @($op))
  $task.Wait(-1) | Out-Null
  $task.Result
}

[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime] | Out-Null
$managerType = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]
$propsType = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties]

# The app's log so far (the app still writing it).
function ReadLog {
  try {
    $f = [System.IO.File]::Open((Resolve-Path $log), 'Open', 'Read', 'ReadWrite')
    try { (New-Object System.IO.StreamReader($f)).ReadToEnd() } finally { $f.Dispose() }
  } catch { "" }
}

function Heard([string]$line) {
  $deadline = (Get-Date).AddSeconds(5)
  while ((Get-Date) -lt $deadline) {
    if ((ReadLog) -match [regex]::Escape("mediasession: $line")) { return $true }
    Start-Sleep -Milliseconds 100
  }
  return $false
}

function Props($session) { Await ($session.TryGetMediaPropertiesAsync()) $propsType }

$env:STIPPLE_DEBUG_MEDIA = "1"
$app = Start-Process -FilePath $Exe -ArgumentList '--seconds', '60', '--play' `
  -RedirectStandardOutput $log -RedirectStandardError $err -PassThru
try {
  $manager = Await ($managerType::RequestAsync()) $managerType
  Check "the session manager" ($null -ne $manager)
  # The app's session: the one whose title is the first track's.
  $session = $null
  $deadline = (Get-Date).AddSeconds(20)
  while ($null -eq $session -and (Get-Date) -lt $deadline -and -not $app.HasExited) {
    foreach ($s in $manager.GetSessions()) {
      $p = Props $s
      Write-Host "session $($s.SourceAppUserModelId): '$($p.Title)' by '$($p.Artist)'"
      if ($p.Title -eq 'Stipple Overture') { $session = $s }
    }
    if ($null -eq $session) { Start-Sleep -Milliseconds 500 }
  }
  Check "a session with the app's title" ($null -ne $session)
  if ($null -ne $session) {
    $p = Props $session
    Check "the artist" ($p.Artist -eq 'The Example Ensemble') "'$($p.Artist)'"
    Check "the album" ($p.AlbumTitle -eq 'Pretend Music') "'$($p.AlbumTitle)'"
    Check "the artwork" ($null -ne $p.Thumbnail)
    $info = $session.GetPlaybackInfo()
    Write-Host "status $($info.PlaybackStatus), next $($info.Controls.IsNextEnabled), seek $($info.Controls.IsPlaybackPositionEnabled)"
    Check "playing" ("$($info.PlaybackStatus)" -eq 'Playing') "$($info.PlaybackStatus)"
    Check "Next is enabled" ([bool]$info.Controls.IsNextEnabled)
    $timeline = $session.GetTimelineProperties()
    Write-Host "timeline $($timeline.StartTime) to $($timeline.EndTime), at $($timeline.Position)"
    Check "the timeline's end" ([int]$timeline.EndTime.TotalSeconds -eq 228) "$($timeline.EndTime)"

    $ok = Await ($session.TryTogglePlayPauseAsync()) ([bool])
    Check "TryTogglePlayPauseAsync is taken" $ok
    Check "the toggle reaches the app as Pause" (Heard "command Pause")
    $ok = Await ($session.TrySkipNextAsync()) ([bool])
    Check "TrySkipNextAsync is taken" $ok
    Check "Next reaches the app" (Heard "command Next")
    $ok = Await ($session.TryChangePlaybackPositionAsync([long]300000000)) ([bool])
    Check "TryChangePlaybackPositionAsync is taken" $ok
    Check "the position reaches the app as SeekTo(30s)" (Heard "command SeekTo(30s)")
    $title = $null
    $deadline = (Get-Date).AddSeconds(5)
    while ($title -ne 'Second Movement' -and (Get-Date) -lt $deadline) {
      Start-Sleep -Milliseconds 200
      $title = (Props $session).Title
    }
    Check "the session shows the next title" ($title -eq 'Second Movement') "'$title'"
    Check "and paused" ("$($session.GetPlaybackInfo().PlaybackStatus)" -eq 'Paused') "$($session.GetPlaybackInfo().PlaybackStatus)"
  }
} catch {
  Check "the run" $false "$_"
} finally {
  if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force }
  Start-Sleep -Milliseconds 500
  Write-Host "----- mediasession log"
  ReadLog
  Get-Content $err -ErrorAction SilentlyContinue
}

if ($script:failed -gt 0) {
  Write-Host "media session (Windows): $($script:failed) checks failed"
  exit 1
}
Write-Host "media session (Windows): all checks passed"

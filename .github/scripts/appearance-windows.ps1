# The system's app mode (light or dark) switched while a Stipple app runs,
# on Windows:
#
#   .github\scripts\appearance-windows.ps1 <textinput.exe> [out dir]
#
# textinput runs under Theme::native() (STIPPLE_TEXTINPUT_NATIVE) and logs
# its look (STIPPLE_TEXTINPUT_THEME). The backend reads dark mode from
# AppsUseLightTheme under HKCU\Software\Microsoft\Windows\CurrentVersion\
# Themes\Personalize, and its window procedure hears a change as
# WM_SETTINGCHANGE naming "ImmersiveColorSet" (what Settings broadcasts when
# the mode changes). So this does what Settings does: it writes
# AppsUseLightTheme and SystemUsesLightTheme, then broadcasts
# WM_SETTINGCHANGE with lParam "ImmersiveColorSet" to the top-level windows
# (SendMessageTimeout, HWND_BROADCAST).
#
# Light to start with (1), then dark (0), then light again. Each time the app
# must log the new look (`textinput: theme dark|light`), and a screenshot of
# its client area must turn dark and light with it: the luma of its left
# edge, the window's background, below 100 in the dark and above 150 in the
# light. The values are put back as they were at the end. Screenshots land
# in the out dir as windows-appearance-*.png. Exits 1 with what failed (as
# ::error:: lines on GitHub).
param([string]$App, [string]$Out = "visual_output")

$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$log = Join-Path $Out 'windows-appearance.log'
$err = Join-Path $Out 'windows-appearance-err.log'
$title = 'Stipple Text Input'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
$names = @('AppsUseLightTheme', 'SystemUsesLightTheme')

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public struct ARECT { public int Left, Top, Right, Bottom; }
public struct APOINT { public int X, Y; }
public static class Appearance {
  [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  static extern IntPtr SendMessageTimeoutW(IntPtr hWnd, uint msg, UIntPtr wParam, string lParam,
    uint flags, uint timeout, out UIntPtr result);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out ARECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref APOINT p);
  [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(APOINT p);
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint flags);
  // WM_SETTINGCHANGE to every top-level window, as Settings sends it;
  // SMTO_ABORTIFHUNG, 5 s per window. Nonzero when every window answered.
  public static long Broadcast(string setting) {
    UIntPtr result;
    return (long)SendMessageTimeoutW((IntPtr)0xffff, 0x001A, UIntPtr.Zero, setting, 0x0002, 5000, out result);
  }
  // The top-level window under a screen point (GA_ROOT: the point can land
  // on a native child control).
  public static IntPtr RootAt(int x, int y) {
    var p = new APOINT { X = x, Y = y };
    return GetAncestor(WindowFromPoint(p), 2);
  }
}
"@
[Appearance]::SetProcessDPIAware() | Out-Null

$failures = New-Object System.Collections.Generic.List[string]
function Fail([string]$What) {
  $failures.Add($What)
  Write-Host "FAILED: $What"
}

function Read-Shared($path) {
  try {
    $fs = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
    $r = New-Object IO.StreamReader($fs, [Text.Encoding]::UTF8)
    $t = $r.ReadToEnd(); $r.Close(); return $t
  } catch { return '' }
}

# Wait up to $Seconds for the $Nth line of the app's log that is $Line.
function Wait-Line([string]$Line, [int]$Seconds = 20, [int]$Nth = 1) {
  $deadline = [DateTime]::Now.AddSeconds($Seconds)
  do {
    $lines = @((Read-Shared $log) -split "`r?`n" | Where-Object { $_ -eq $Line })
    if ($lines.Count -ge $Nth) { return $true }
    Start-Sleep -Milliseconds 200
  } while ([DateTime]::Now -lt $deadline)
  Write-Host "timed out waiting for: $Line"
  return $false
}

# The mode: 1 light, 0 dark, written where Settings writes it, then
# announced as Settings announces it.
function Set-Mode([int]$Light) {
  foreach ($n in $names) {
    New-ItemProperty -Path $key -Name $n -Value $Light -PropertyType DWord -Force | Out-Null
  }
  $answered = [Appearance]::Broadcast('ImmersiveColorSet')
  $now = (Get-ItemProperty -Path $key).AppsUseLightTheme
  Write-Host "== AppsUseLightTheme=$now, WM_SETTINGCHANGE ImmersiveColorSet broadcast (all answered: $($answered -ne 0))"
}

# Screenshot the window's client area to windows-appearance-$Name.png and
# return the mean luma of its left edge (the left 3%, the middle half of the
# height).
function Shot([string]$Name) {
  $hwnd = [Appearance]::FindWindowW([NullString]::Value, $title)
  if ($hwnd -eq [IntPtr]::Zero) { throw "no window titled '$title'" }
  # In front of everything (HWND_TOPMOST; SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE).
  [Appearance]::SetForegroundWindow($hwnd) | Out-Null
  [Appearance]::SetWindowPos($hwnd, [IntPtr](-1), 0, 0, 0, 0, 0x13) | Out-Null
  Start-Sleep -Milliseconds 500
  $r = New-Object ARECT
  [Appearance]::GetClientRect($hwnd, [ref]$r) | Out-Null
  $p = New-Object APOINT
  [Appearance]::ClientToScreen($hwnd, [ref]$p) | Out-Null
  $w = $r.Right; $h = $r.Bottom
  if ($w -le 0 -or $h -le 0) { throw "the window's client area is ${w}x${h}" }
  if ([Appearance]::RootAt($p.X + 4, $p.Y + [int]($h / 2)) -ne $hwnd) { throw "another window covers '$title'" }
  $bmp = New-Object System.Drawing.Bitmap($w, $h)
  $gfx = [System.Drawing.Graphics]::FromImage($bmp)
  try {
    $gfx.CopyFromScreen($p.X, $p.Y, 0, 0, $bmp.Size)
    $bmp.Save((Join-Path (Resolve-Path $Out) "windows-appearance-$Name.png"))
    $edgeW = [Math]::Max(2, [int]($w * 3 / 100))
    $sum = 0.0; $n = 0
    for ($y = [int]($h / 4); $y -lt [int]($h * 3 / 4); $y += 2) {
      for ($x = 0; $x -lt $edgeW; $x++) {
        $c = $bmp.GetPixel($x, $y)
        $sum += 0.299 * $c.R + 0.587 * $c.G + 0.114 * $c.B; $n++
      }
    }
    $luma = [int]($sum / $n)
    Write-Host "${Name}: ${w}x${h} client area at $($p.X),$($p.Y), edge luma $luma"
    return $luma
  } finally {
    $gfx.Dispose(); $bmp.Dispose()
  }
}

# What the registry held, to put back.
if (-not (Test-Path $key)) { New-Item -Path $key -Force | Out-Null }
$saved = @{}
$props = Get-ItemProperty -Path $key -ErrorAction SilentlyContinue
foreach ($n in $names) { $saved[$n] = if ($props -and $null -ne $props.$n) { $props.$n } else { $null } }
Write-Host "before: AppsUseLightTheme=$($saved['AppsUseLightTheme']) SystemUsesLightTheme=$($saved['SystemUsesLightTheme'])"

$proc = $null
try {
  Set-Mode 1
  $env:STIPPLE_TEXTINPUT_NATIVE = '1'
  $env:STIPPLE_TEXTINPUT_THEME = '1'
  $proc = Start-Process -FilePath $App -PassThru -RedirectStandardOutput $log -RedirectStandardError $err
  if (-not (Wait-Line 'textinput: theme light' 30)) {
    Fail "the app didn't log 'textinput: theme light' at start"
  } else {
    Start-Sleep -Seconds 1
    $light = Shot 'light'
    if ($light -le 150) { Fail "the light window's edge luma is $light, not above 150" }

    Set-Mode 0
    if (Wait-Line 'textinput: theme dark' 20) {
      Start-Sleep -Seconds 1
      $dark = Shot 'dark'
      if ($dark -ge 100) { Fail "the dark window's edge luma is $dark, not below 100" }
    } else {
      Fail "no 'textinput: theme dark' after AppsUseLightTheme=0 and the ImmersiveColorSet broadcast"
    }

    Set-Mode 1
    if (Wait-Line 'textinput: theme light' 20 2) {
      Start-Sleep -Seconds 1
      $back = Shot 'light-again'
      if ($back -le 150) { Fail "the window back in light has edge luma $back, not above 150" }
    } else {
      Fail "no second 'textinput: theme light' after AppsUseLightTheme=1 and the broadcast"
    }
    if ($proc.HasExited) { Fail "the app exited during the checks (code $($proc.ExitCode))" }
  }
} catch {
  Fail "$($_.Exception.Message) ($($_.InvocationInfo.PositionMessage))"
} finally {
  if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
  # Put the mode back as it was, and say so.
  foreach ($n in $names) {
    if ($null -eq $saved[$n]) {
      Remove-ItemProperty -Path $key -Name $n -ErrorAction SilentlyContinue
    } else {
      New-ItemProperty -Path $key -Name $n -Value $saved[$n] -PropertyType DWord -Force | Out-Null
    }
  }
  [Appearance]::Broadcast('ImmersiveColorSet') | Out-Null
}

Start-Sleep -Milliseconds 500
Write-Host '=== windows-appearance.log ==='
Read-Shared $log | Write-Host
Write-Host '=== windows-appearance-err.log (tail) ==='
(Read-Shared $err) -split "`r?`n" | Select-Object -Last 20 | Write-Host

if ($failures.Count -gt 0) {
  foreach ($f in $failures) { Write-Host "::error title=Windows appearance::$f" }
  Write-Host 'appearance checks failed'
  exit 1
}
Write-Host 'appearance checks passed: the app mode followed live, dark and back to light'
exit 0

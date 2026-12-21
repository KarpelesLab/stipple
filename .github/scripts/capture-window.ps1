# Launch a Stipple example, screenshot just its window, and stop it.
# -Arguments are passed to the example; -Title is its window title; -Log, if
# given, is where its standard error goes. Raise the window for capture
# even when Windows refuses the request for foreground focus.
# -MagentaBackdrop puts a solid window just under the example for glass.
param(
  [string]$Exe, [string]$Out, [string]$Title = "Stipple", [string]$Arguments = "",
  [string]$Log = "", [switch]$Topmost = $true, [switch]$MagentaBackdrop
)

New-Item -ItemType Directory -Force -Path (Split-Path $Out) | Out-Null
# Don't launch a separate terminal that can cover the example.
$start = @{ FilePath = $Exe; PassThru = $true; NoNewWindow = $true }
if ($Arguments) { $start.ArgumentList = $Arguments }
if ($Log) { $start.RedirectStandardError = $Log }
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public struct RECT { public int Left, Top, Right, Bottom; }
public static class Win {
  struct POINT { public int X, Y; }
  [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint flags);
  public static IntPtr WindowAtCenter(RECT r) {
    var p = new POINT { X = (r.Left + r.Right) / 2, Y = (r.Top + r.Bottom) / 2 };
    // GA_ROOT, since the point can land on a native child control.
    return GetAncestor(WindowFromPoint(p), 2);
  }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  // The extended frame bounds exclude the invisible resize borders.
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
}
"@
[Win]::SetProcessDPIAware() | Out-Null
$proc = Start-Process @start
$backdrop = $bmp = $gfx = $null
try {
  Start-Sleep -Seconds 5
  # PowerShell turns $null into "" for a string parameter; this stays a real null.
  $hwnd = [Win]::FindWindowW([NullString]::Value, $Title)
  if ($hwnd -eq [IntPtr]::Zero) { throw "no window titled '$Title'" }
  [Win]::SetForegroundWindow($hwnd) | Out-Null
  $r = New-Object RECT
  if ([Win]::DwmGetWindowAttribute($hwnd, 9, [ref]$r, 16) -ne 0) { throw "no frame bounds for '$Title'" }
  $w = $r.Right - $r.Left; $h = $r.Bottom - $r.Top
  $bmp = New-Object System.Drawing.Bitmap($w, $h)
  $gfx = [System.Drawing.Graphics]::FromImage($bmp)
  if ($MagentaBackdrop) {
    # Show the backdrop after the example and its console.
    Add-Type -AssemblyName System.Windows.Forms
    $backdrop = New-Object System.Windows.Forms.Form
    $backdrop.FormBorderStyle = 'None'
    $backdrop.StartPosition = 'Manual'
    $backdrop.Bounds = [System.Drawing.Rectangle]::new($r.Left, $r.Top, $w, $h)
    $backdrop.BackColor = [System.Drawing.Color]::Magenta
    $backdrop.TopMost = $true
    $backdrop.Show()
    $backdrop.Refresh()
    [System.Windows.Forms.Application]::DoEvents()
  }
  # HWND_TOPMOST; SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE.
  if ($Topmost -or $MagentaBackdrop) {
    if (-not [Win]::SetWindowPos($hwnd, [IntPtr](-1), 0, 0, 0, 0, 0x13)) { throw "couldn't raise '$Title'" }
  }
  if ($MagentaBackdrop) {
    if (-not [Win]::SetWindowPos($backdrop.Handle, $hwnd, 0, 0, 0, 0, 0x13)) { throw "couldn't position backdrop" }
  }
  Start-Sleep -Seconds 1
  if ([Win]::WindowAtCenter($r) -ne $hwnd) { throw "another window covers '$Title' at capture time" }
  $gfx.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $PWD $Out))
  Write-Host "Saved $Out (${w}x${h})"
  if ($MagentaBackdrop) {
    # GW_HWNDNEXT includes invisible windows. Move Glass off the sample
    # without changing z-order (NOSIZE | NOZORDER | NOACTIVATE) and read
    # what was behind the same pixel.
    $sample = $bmp.GetPixel(30, 120)
    if (-not [Win]::SetWindowPos($hwnd, [IntPtr]::Zero, $r.Right, $r.Top, 0, 0, 0x15)) { throw "couldn't move '$Title'" }
    for ($i = 0; $i -lt 40; $i++) {
      [System.Windows.Forms.Application]::DoEvents()
      Start-Sleep -Milliseconds 50
      $gfx.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
      $behind = $bmp.GetPixel(30, 120)
      if ($behind.ToArgb() -eq $backdrop.BackColor.ToArgb()) { break }
    }
    Write-Host "Through '$Title': $sample, behind it: $behind"
    if ($i -eq 40) { throw "backdrop didn't appear behind '$Title'" }
  }
} finally {
  if ($gfx) { $gfx.Dispose() }
  if ($bmp) { $bmp.Dispose() }
  if ($backdrop) { $backdrop.Dispose() }
  Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 1
}

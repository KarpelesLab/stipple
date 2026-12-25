# The wheel and modified keys on Windows, as a mouse and a keyboard give
# them: SendInput (MOUSEEVENTF_WHEEL and MOUSEEVENTF_HWHEEL at the pointer,
# keys with their scan codes and Ctrl or Shift held), into the examples the
# X11 jobs drive with xdotool, with those jobs' checks
# (.github/workflows/visual.yml: interaction-x11, visual-scroll,
# visual-table, visual-clipboard):
#
# - pointerdemo: a notch down and up (dy 1 and -1 lines), tilted right and
#   left (dx 1 and -1), a precision touchpad's quarter notch (0.25 lines),
#   Shift+right click and Ctrl+click (the modifiers on pointer events).
# - scrolldemo: eight notches over the list scroll it (more than 2,000
#   pixels of the window change); a mouse drag over it doesn't.
# - tabledemo: the wheel over the body scrolls the rows; a sideways wheel
#   scrolls the columns and their headers, the frozen "#" column and its
#   header staying put, and UI Automation's HorizontalScrollPercent goes
#   from 0 to 100.
# - rawkeys: the Control key, Ctrl+D, Shift+A (with its text), Tab and
#   Shift+Tab (the left Shift's side) reach the element with their physical
#   keys and modifiers; the menu's Ctrl+T runs its command and never reaches
#   it.
# - clipboarddemo: Shift+Left twice selects two characters, which typing
#   replaces; Ctrl+A selects all, which typing replaces; Ctrl+A, Ctrl+C puts
#   the field on the clipboard (Get-Clipboard reads it), End, Ctrl+V doubles
#   it. The app prints each change as "field: <text>".
#
# Logs and screenshots go to OUT (wk-NAME.log, windows-*.png).
#
#   .github\scripts\wheel-keys-windows.ps1 [-Bin target\release\examples] [-Out visual_output]
#
# Each window is moved to the screen's top-left and kept on top; positions
# are the X11 jobs' (the client area's, in logical pixels, times the
# window's DPI scale). Exits 1, with ::error:: lines, if a check fails.
param(
  [string]$Bin = ".\target\release\examples",
  [string]$Out = "visual_output"
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $Out | Out-Null
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -ReferencedAssemblies System.Drawing @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public static class WK {
  [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT {
    public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT {
    public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] public struct UNION {
    [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public UNION u; }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, IntPtr pid);
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint type);
  [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vk);
  [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint n, INPUT[] inputs, int size);

  static uint Send(params INPUT[] inputs) {
    return SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
  }
  // The arrows, Home, End, Page Up/Down, Insert and Delete are the gray
  // keys (extended); without the flag their scan codes are the keypad's.
  static bool Extended(ushort vk) { return (vk >= 0x21 && vk <= 0x28) || vk == 0x2D || vk == 0x2E; }
  static INPUT KeyInput(ushort vk, bool up) {
    var i = new INPUT { type = 1 };
    uint flags = (up ? 2u : 0u) | (Extended(vk) ? 1u : 0u);
    i.u.ki = new KEYBDINPUT { wVk = vk, wScan = (ushort)MapVirtualKeyW(vk, 0), dwFlags = flags };
    return i;
  }
  public static uint KeyDown(ushort vk) { return Send(KeyInput(vk, false)); }
  public static uint KeyUp(ushort vk) { return Send(KeyInput(vk, true)); }
  static INPUT MouseInput(uint flags, uint data) {
    var i = new INPUT { type = 0 };
    i.u.mi = new MOUSEINPUT { dwFlags = flags, mouseData = data };
    return i;
  }
  // A wheel turn of `delta` (120 a notch; positive away from the user, or
  // to the right sideways) at the pointer.
  public static uint Wheel(bool sideways, int delta) {
    return Send(MouseInput(sideways ? 0x1000u : 0x0800u, unchecked((uint)delta)));
  }
  // Left (2/4) or right (8/0x10) button down and up at the pointer.
  public static uint Button(bool right, bool down) {
    return Send(MouseInput(right ? (down ? 8u : 0x10u) : (down ? 2u : 4u), 0));
  }
  // SetForegroundWindow, from a thread sharing the foreground's input state
  // when the foreground lock refuses it.
  public static bool Foreground(IntPtr h) {
    if (GetForegroundWindow() == h) return true;
    SetForegroundWindow(h);
    if (GetForegroundWindow() == h) return true;
    uint me = GetCurrentThreadId();
    uint fg = GetWindowThreadProcessId(GetForegroundWindow(), IntPtr.Zero);
    bool att = fg != 0 && fg != me && AttachThreadInput(me, fg, true);
    BringWindowToTop(h);
    SetForegroundWindow(h);
    if (att) AttachThreadInput(me, fg, false);
    return GetForegroundWindow() == h;
  }
  public static POINT Origin(IntPtr h) {
    var p = new POINT(); ClientToScreen(h, ref p); return p;
  }
  // The client area, as the X11 jobs' `import` of the window.
  public static void Shot(IntPtr h, string file) {
    RECT c; GetClientRect(h, out c);
    var p = Origin(h);
    using (var bmp = new Bitmap(c.Right, c.Bottom))
    using (var g = Graphics.FromImage(bmp)) {
      g.CopyFromScreen(p.X, p.Y, 0, 0, bmp.Size);
      bmp.Save(file, ImageFormat.Png);
    }
  }
  // `compare -metric AE`: the pixels that differ, in a crop (w 0: all).
  public static int AE(string a, string b, int x, int y, int w, int h) {
    using (var A = new Bitmap(a)) using (var B = new Bitmap(b)) {
      if (w <= 0) { x = 0; y = 0; w = Math.Min(A.Width, B.Width); h = Math.Min(A.Height, B.Height); }
      var r = new Rectangle(x, y, w, h);
      var da = A.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
      var db = B.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
      var ra = new byte[w * 4]; var rb = new byte[w * 4];
      int n = 0;
      for (int j = 0; j < h; j++) {
        Marshal.Copy(IntPtr.Add(da.Scan0, j * da.Stride), ra, 0, w * 4);
        Marshal.Copy(IntPtr.Add(db.Scan0, j * db.Stride), rb, 0, w * 4);
        for (int i = 0; i < w * 4; i += 4)
          if (ra[i] != rb[i] || ra[i + 1] != rb[i + 1] || ra[i + 2] != rb[i + 2]) n++;
      }
      A.UnlockBits(da); B.UnlockBits(db);
      return n;
    }
  }
}
"@
[WK]::SetProcessDPIAware() | Out-Null

$script:failures = @()
function Check([bool]$Ok, [string]$What) {
  if ($Ok) { Write-Host "ok: $What" }
  else { Write-Host "::error::wheel and keys (Windows): $What"; $script:failures += $What }
}

# The app's stdout, read while it holds the file open.
function Read-Log($app) {
  try {
    $fs = [IO.File]::Open($app.Log, 'Open', 'Read', 'ReadWrite')
    $r = New-Object IO.StreamReader($fs, [Text.Encoding]::UTF8)
    $t = $r.ReadToEnd(); $r.Close(); return $t
  } catch { return '' }
}
# Whether a line of the log matches the regex, within a few seconds.
function Wait-Line($app, [string]$Pattern, [int]$Ms = 3000) {
  for ($t = 0; $t -le $Ms; $t += 100) {
    foreach ($l in ((Read-Log $app) -split "`r?`n")) { if ($l -match $Pattern) { return $true } }
    Start-Sleep -Milliseconds 100
  }
  return $false
}
function Expect-Line($app, [string]$Pattern, [string]$What) {
  Check (Wait-Line $app $Pattern) "$What (a line matching '$Pattern' in $($app.Name)'s log)"
}

function Start-App([string]$Name, [string]$Arguments = "") {
  $log = Join-Path $Out "wk-$Name.log"
  $start = @{ FilePath = (Join-Path $Bin "$Name.exe"); PassThru = $true; NoNewWindow = $true
    RedirectStandardOutput = $log; RedirectStandardError = (Join-Path $Out "wk-$Name.err.log") }
  if ($Arguments) { $start.ArgumentList = $Arguments }
  $proc = Start-Process @start
  $hwnd = [IntPtr]::Zero
  for ($i = 0; $i -lt 80 -and $hwnd -eq [IntPtr]::Zero; $i++) {
    Start-Sleep -Milliseconds 250
    $proc.Refresh()
    $hwnd = $proc.MainWindowHandle
  }
  if ($hwnd -eq [IntPtr]::Zero) { throw "$Name opened no window" }
  # Top-left, on top (HWND_TOPMOST; SWP_NOSIZE | SWP_SHOWWINDOW).
  [WK]::SetWindowPos($hwnd, [IntPtr](-1), 0, 0, 0, 0, 0x41) | Out-Null
  Start-Sleep -Milliseconds 500
  $fg = [WK]::Foreground($hwnd)
  $scale = [WK]::GetDpiForWindow($hwnd) / 96.0
  if ($scale -le 0) { $scale = 1.0 }
  $o = [WK]::Origin($hwnd)
  Write-Host "$Name`: window 0x$('{0:x}' -f [int64]$hwnd), client at ($($o.X), $($o.Y)), scale $scale, foreground $fg"
  Start-Sleep -Seconds 2
  return @{ Name = $Name; Proc = $proc; Hwnd = $hwnd; Log = $log; Scale = $scale }
}
function Stop-App($app) {
  if ($app) { Stop-Process -Id $app.Proc.Id -Force -ErrorAction SilentlyContinue }
  Start-Sleep -Milliseconds 500
}

# The pointer at (x, y) of the client area, in logical pixels.
function Move-To($app, [double]$X, [double]$Y) {
  $o = [WK]::Origin($app.Hwnd)
  $px = $o.X + [int]($X * $app.Scale); $py = $o.Y + [int]($Y * $app.Scale)
  [WK]::SetCursorPos($px + 1, $py) | Out-Null
  Start-Sleep -Milliseconds 50
  [WK]::SetCursorPos($px, $py) | Out-Null
  Start-Sleep -Milliseconds 100
}
function Wheel([int]$Delta, [switch]$Sideways) {
  if ([WK]::Wheel([bool]$Sideways, $Delta) -ne 1) { throw "SendInput sent no wheel" }
  Start-Sleep -Milliseconds 100
}
function Click($app, [double]$X, [double]$Y, [switch]$Right, [int[]]$Holding = @()) {
  Move-To $app $X $Y
  foreach ($m in $Holding) { [WK]::KeyDown($m) | Out-Null }
  [WK]::Button([bool]$Right, $true) | Out-Null
  Start-Sleep -Milliseconds 60
  [WK]::Button([bool]$Right, $false) | Out-Null
  foreach ($m in $Holding) { [WK]::KeyUp($m) | Out-Null }
  Start-Sleep -Milliseconds 200
}

$VK = @{ Shift = 0x10; Ctrl = 0x11; Tab = 0x09; End = 0x23; Home = 0x24; Left = 0x25 }
# A key (a VK, or a letter) with modifiers held, pressed in order and let go
# in reverse, as typed.
function Key($Key, [int[]]$Holding = @()) {
  if ($Key -is [string]) { $Key = [int][char]$Key.ToUpper() }
  foreach ($m in $Holding) { [WK]::KeyDown($m) | Out-Null; Start-Sleep -Milliseconds 30 }
  [WK]::KeyDown($Key) | Out-Null
  Start-Sleep -Milliseconds 30
  [WK]::KeyUp($Key) | Out-Null
  [array]::Reverse($Holding)
  foreach ($m in $Holding) { Start-Sleep -Milliseconds 30; [WK]::KeyUp($m) | Out-Null }
  Start-Sleep -Milliseconds 150
}
function Type-Text([string]$Text) {
  foreach ($c in $Text.ToCharArray()) {
    if ([char]::IsUpper($c)) { Key ([string]$c) @($VK.Shift) } else { Key ([string]$c) }
  }
}

function Shot($app, [string]$Name) {
  $file = Join-Path (Get-Location) (Join-Path $Out "$Name.png")
  [WK]::Shot($app.Hwnd, $file)
  return $file
}
# The pixels that differ, in a crop @(w, h, x, y) in logical pixels.
function AE([string]$A, [string]$B, [double[]]$Crop = @(0, 0, 0, 0), $app = $null) {
  $s = if ($app) { $app.Scale } else { 1.0 }
  return [WK]::AE($A, $B, [int]($Crop[2] * $s), [int]($Crop[3] * $s), [int]($Crop[0] * $s), [int]($Crop[1] * $s))
}
# Until two frames half a second apart match (a scroll animating is done).
function Settle($app, [string]$Name) {
  $last = Shot $app "$Name"
  for ($i = 0; $i -lt 20; $i++) {
    Start-Sleep -Milliseconds 500
    $now = Shot $app "$Name-now"
    if ((AE $last $now) -eq 0) { break }
    Copy-Item $now $last -Force
  }
  Remove-Item (Join-Path $Out "$Name-now.png") -ErrorAction SilentlyContinue
  return $last
}
function Scroll-Percents($app) {
  $root = [System.Windows.Automation.AutomationElement]::FromHandle($app.Hwnd)
  $cond = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::IsScrollPatternAvailableProperty, $true)
  $found = @()
  foreach ($e in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)) {
    $s = $e.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).Current
    $found += "{0} '{1}' h={2} v={3}" -f $e.Current.ControlType.ProgrammaticName, $e.Current.Name,
      [math]::Round($s.HorizontalScrollPercent), [math]::Round($s.VerticalScrollPercent)
  }
  return $found
}

$app = $null
try {
  # --- pointerdemo: the wheel's units, modifiers on pointer events --------
  $app = Start-App pointerdemo
  Move-To $app 200 150
  Wheel -120
  Expect-Line $app '^wheel dx=0 dy=1 unit=Lines' "a notch down is a line down"
  Wheel 120
  Expect-Line $app '^wheel dx=0 dy=-1 unit=Lines' "a notch up is a line up"
  Wheel 120 -Sideways
  Expect-Line $app '^wheel dx=1 dy=0 unit=Lines' "a tilt right is a line right"
  Wheel -120 -Sideways
  Expect-Line $app '^wheel dx=-1 dy=0 unit=Lines' "a tilt left is a line left"
  Wheel -30
  Expect-Line $app '^wheel dx=0 dy=0\.25 unit=Lines' "a precision touchpad's quarter notch is a quarter line"
  Click $app 200 150 -Right -Holding @($VK.Shift)
  Expect-Line $app '^pointer Down button=Some\(Right\) .* shift=true' "Shift+right click"
  Click $app 200 150 -Holding @($VK.Ctrl)
  Expect-Line $app '^pointer Down button=Some\(Left\) .* ctrl=true' "Ctrl+click"
  Write-Host "=== pointerdemo ==="; Read-Log $app | Write-Host
  Stop-App $app; $app = $null

  # --- scrolldemo: the wheel over the list (visual-scroll) ----------------
  $app = Start-App scrolldemo
  $before = Shot $app "windows-scroll-before"
  Move-To $app 210 200
  for ($i = 0; $i -lt 8; $i++) { Wheel -120 }
  Start-Sleep -Seconds 1
  $after = Settle $app "windows-scroll-after"
  $n = AE $before $after
  Check ($n -gt 2000) "the wheel scrolled the list: $n pixels changed"
  # A mouse drag over it doesn't scroll it (dragging is for fingers).
  Move-To $app 210 300
  [WK]::Button($false, $true) | Out-Null
  foreach ($y in 280, 260, 240, 220, 200, 180) { Move-To $app 210 $y }
  [WK]::Button($false, $false) | Out-Null
  Start-Sleep -Seconds 1
  $dragged = Shot $app "windows-scroll-dragged"
  $n = AE $after $dragged
  Check ($n -lt 200) "a mouse drag over the list didn't scroll it: $n pixels changed"
  Stop-App $app; $app = $null

  # --- tabledemo: the wheel and the sideways wheel (visual-table) ---------
  $app = Start-App tabledemo
  $start = Shot $app "windows-table"
  Move-To $app 250 300
  for ($i = 0; $i -lt 8; $i++) { Wheel -120 }
  Move-To $app 252 302
  Start-Sleep -Seconds 1
  $scrolled = Settle $app "windows-table-scrolled"
  $n = AE $start $scrolled
  Check ($n -gt 2000) "the wheel scrolled the table: $n pixels changed"
  $percents = @(Scroll-Percents $app)
  Write-Host "scroll patterns before sideways: $($percents -join '; ')"
  Move-To $app 250 300
  for ($i = 0; $i -lt 20; $i++) { Wheel 120 -Sideways }
  Start-Sleep -Seconds 1
  $side = Settle $app "windows-table-sideways"
  $frozen = AE $scrolled $side @(60, 370, 20, 100) $app
  $frozenHead = AE $scrolled $side @(60, 22, 20, 74) $app
  $head = AE $scrolled $side @(380, 22, 90, 74) $app
  $body = AE $scrolled $side @(380, 370, 90, 100) $app
  Check ($frozen -eq 0 -and $frozenHead -eq 0 -and $head -gt 300 -and $body -gt 5000) `
    "sideways: frozen column $frozen and its header $frozenHead unchanged, the other headers $head and the body $body changed"
  $after = @(Scroll-Percents $app)
  Write-Host "scroll patterns after sideways: $($after -join '; ')"
  # The table (a DataGrid) carries the Scroll pattern of its body, both
  # ways: its columns' HorizontalScrollPercent went from 0 to 100.
  Check ((($percents -match '^ControlType\.DataGrid .* h=0 ').Count -gt 0) -and (($after -match '^ControlType\.DataGrid .* h=100 ').Count -gt 0)) `
    "the table's scroll pattern went from h=0 to h=100"
  Stop-App $app; $app = $null

  # --- rawkeys: physical keys and modifiers (interaction-x11) ------------
  $app = Start-App rawkeys
  Key $VK.Tab                       # focus the element (no raw handler yet)
  Key 'd' @($VK.Ctrl)
  Key 'A' @($VK.Shift)
  Key $VK.Tab
  Key $VK.Tab @($VK.Shift)
  Key 't' @($VK.Ctrl)               # the menu's New Tab
  Start-Sleep -Seconds 1
  Expect-Line $app "^rawkeys: Pressed Control phys=ControlLeft .* loc=Left" "the Control key, the left one"
  Expect-Line $app "^rawkeys: Pressed Char\('d'\) phys=KeyD mods=ctrl\+ " "Ctrl+D"
  Expect-Line $app "^rawkeys: Pressed Char\('A'\) phys=KeyA mods=shift\+ .*text=Some\(`"A`"\)" "Shift+A, with its text"
  Expect-Line $app "^rawkeys: Pressed Tab phys=Tab mods=- " "Tab"
  Expect-Line $app "^rawkeys: Pressed Tab phys=Tab mods=shift\+ sides=0x02" "Shift+Tab, the left Shift"
  Expect-Line $app "^rawkeys: menu new tab" "Ctrl+T runs the menu's command"
  Check (-not (Wait-Line $app "^rawkeys: Pressed Char\('t'\)" 200)) "Ctrl+T never reached the element"
  Write-Host "=== rawkeys ==="; Read-Log $app | Write-Host
  Stop-App $app; $app = $null

  # --- clipboarddemo: Shift-select, Ctrl+A, Ctrl+C / Ctrl+V ---------------
  Set-Clipboard -Value "before"
  $app = Start-App clipboarddemo
  Key $VK.Tab                       # focus the field ("Clip")
  $before = Shot $app "windows-clip-before"
  Key $VK.End
  Key $VK.Left @($VK.Shift)
  Key $VK.Left @($VK.Shift)
  Type-Text "X"
  Expect-Line $app '^field: ClX$' "Shift+Left twice selected two characters, which X replaced"
  Key 'a' @($VK.Ctrl)
  Type-Text "Yy"
  Expect-Line $app '^field: Yy$' "Ctrl+A selected all, which Yy replaced"
  Key 'a' @($VK.Ctrl)
  Type-Text "Copy"
  Expect-Line $app '^field: Copy$' "Ctrl+A again, Copy"
  Key 'a' @($VK.Ctrl)
  Key 'c' @($VK.Ctrl)
  Start-Sleep -Milliseconds 500
  $clip = Get-Clipboard
  Check ($clip -eq "Copy") "Ctrl+C put the field on the clipboard: '$clip'"
  Key $VK.End
  Key 'v' @($VK.Ctrl)
  Expect-Line $app '^field: CopyCopy$' "End, Ctrl+V doubled the field"
  $after = Shot $app "windows-clip-after"
  $n = AE $before $after
  Check ($n -gt 60) "the paste changed the field: $n pixels"
  Write-Host "=== clipboarddemo ==="; Read-Log $app | Write-Host
  Stop-App $app; $app = $null
} catch {
  Check $false "the run stopped: $_"
} finally {
  Stop-App $app
  foreach ($k in $VK.Values) {
    if (([WK]::GetAsyncKeyState($k) -band 0x8000) -ne 0) { [WK]::KeyUp($k) | Out-Null }
  }
}

if ($script:failures.Count -gt 0) {
  Write-Host "wheel and keys (Windows): $($script:failures.Count) failed"
  exit 1
}
Write-Host "wheel and keys (Windows): ok"

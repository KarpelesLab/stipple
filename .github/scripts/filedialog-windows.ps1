# Drive Windows' own file dialogs (IFileOpenDialog / IFileSaveDialog, and
# the open dialog with FOS_PICKFOLDERS) from outside the app, through UI
# Automation and the dialog's own windows, as a user would: `filedialog
# <open|save|folder> --window` opens the dialog from its window's event
# loop; this script finds the dialog (a "#32770" window of the app's
# process, titled as the app asked), puts a path in its "File name" (or
# "Folder") box and presses Open, Save, Select Folder or Cancel. Then it
# checks what the app printed: the path for Open, the path and the file
# written there for Save, the folder and what's in it for a folder, NONE for
# Cancel.
#
# The box and the buttons are classic Win32 controls inside the dialog's
# DirectUI view, which .NET's UI Automation client reports as plain panes
# (ControlType.Pane, no Value or Invoke pattern), so they're found by control
# id (AutomationId) and window class, whatever their control type, or by
# walking the dialog's windows. The text goes in through ValuePattern when
# the element offers it, else WM_SETTEXT on its window, and is read back
# with WM_GETTEXT. A button is pressed through InvokePattern when offered,
# else BM_CLICK posted to it, else WM_COMMAND (BN_CLICKED, IDOK or IDCANCEL)
# posted to the dialog: each only if the dialog is still up after the last.
#
#   .github\scripts\filedialog-windows.ps1 [-Exe <filedialog.exe>] [-Out <dir>]
#       [-Cases open,save,cancel,folder,folder-cancel]
#
# Each failure is a "::error::" line; the script exits 1 if there was one.
param(
  [string]$Exe = ".\target\release\examples\filedialog.exe",
  [string]$Out = "visual_output",
  [string[]]$Cases = @("open", "save", "cancel", "folder", "folder-cancel")
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $Out | Out-Null

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public struct FdRect { public int Left, Top, Right, Bottom; }
public static class Fd {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out FdRect r);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr h);
  [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageTimeoutW")]
  static extern IntPtr SendText(IntPtr h, uint msg, IntPtr w, string l, uint flags, uint ms, out IntPtr result);
  [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageTimeoutW")]
  static extern IntPtr ReadText(IntPtr h, uint msg, IntPtr w, StringBuilder l, uint flags, uint ms, out IntPtr result);
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc cb, IntPtr l);

  const uint WM_SETTEXT = 0x000C, WM_GETTEXT = 0x000D, WM_COMMAND = 0x0111, BM_CLICK = 0x00F5;
  const uint SMTO_ABORTIFHUNG = 2;

  public static string ClassOf(IntPtr h) {
    var s = new StringBuilder(256);
    GetClassNameW(h, s, s.Capacity);
    return s.ToString();
  }
  // Every window under parent, at any depth.
  public static IntPtr[] Descendants(IntPtr parent) {
    var list = new List<IntPtr>();
    EnumChildWindows(parent, (h, l) => { list.Add(h); return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  // The first visible window under parent of class cls and control id id.
  public static IntPtr Find(IntPtr parent, string cls, int id) {
    foreach (var h in Descendants(parent))
      if (IsWindowVisible(h) && GetDlgCtrlID(h) == id && ClassOf(h) == cls) return h;
    return IntPtr.Zero;
  }
  // WM_SETTEXT (the system copies the string across processes).
  public static bool SetText(IntPtr h, string text) {
    IntPtr r;
    return SendText(h, WM_SETTEXT, IntPtr.Zero, text, SMTO_ABORTIFHUNG, 5000, out r) != IntPtr.Zero && r != IntPtr.Zero;
  }
  public static string GetText(IntPtr h) {
    var s = new StringBuilder(4096);
    IntPtr r;
    ReadText(h, WM_GETTEXT, (IntPtr)s.Capacity, s, SMTO_ABORTIFHUNG, 5000, out r);
    return s.ToString();
  }
  // A button's click, as the button handles it.
  public static bool Click(IntPtr button) { return PostMessageW(button, BM_CLICK, IntPtr.Zero, IntPtr.Zero); }
  // What a button sends its dialog when clicked: WM_COMMAND with its id
  // and BN_CLICKED (0) in the high word.
  public static bool Command(IntPtr dialog, int id, IntPtr button) { return PostMessageW(dialog, WM_COMMAND, (IntPtr)id, button); }
}
"@
[Fd]::SetProcessDPIAware() | Out-Null
# (PowerShell's names ignore case: no other variable here is $a, $p, $t,
# $exe, $out or $cases.)
$A = [System.Windows.Automation.AutomationElement]
$T = [System.Windows.Automation.TreeScope]
$P = [System.Windows.Automation.PropertyCondition]
$And = [System.Windows.Automation.AndCondition]
$ValueP = [System.Windows.Automation.ValuePattern]::Pattern
$InvokeP = [System.Windows.Automation.InvokePattern]::Pattern

# A folder of our own, by its long name (TEMP can be an 8.3 path, and the
# dialog hands back long ones).
$base = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { (Resolve-Path $Out).Path }
$dir = Join-Path $base "stipple-dialogs"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$dir = (Get-Item $dir).FullName
$pickPath = Join-Path $dir "pick-me.txt"
Set-Content -Path $pickPath -Value "a file to open"
$savePath = Join-Path $dir "saved-by-dialog.txt"
Remove-Item -Force -ErrorAction SilentlyContinue $savePath
# What examples/filedialog writes (SAVED there).
$saved = "Saved by stipple's filedialog example.`n"
# The folder to pick, with a file in it that the app must list.
$folderPath = Join-Path $dir "a-folder"
New-Item -ItemType Directory -Force -Path $folderPath | Out-Null
Set-Content -Path (Join-Path $folderPath "in-the-folder.txt") -Value "a file in the folder"
$none = "NONE: no file chosen (cancelled, or no dialog here)"

$failures = @()
function Fail($what) {
  Write-Host "::error::filedialog-windows: $what"
  $script:failures += $what
}
function Describe($e) {
  if ($e -eq $null) { return "(no element)" }
  try {
    $cur = $e.Current
    "{0} id=""{1}"" name=""{2}"" class=""{3}"" hwnd=0x{4:x}" -f `
      ($cur.ControlType.ProgrammaticName -replace 'ControlType.', ''), $cur.AutomationId, $cur.Name, $cur.ClassName, $cur.NativeWindowHandle
  } catch { "(gone: $_)" }
}
function Shot($h, $path) {
  try {
    $r = New-Object FdRect
    [Fd]::GetWindowRect($h, [ref]$r) | Out-Null
    $w = $r.Right - $r.Left; $hh = $r.Bottom - $r.Top
    if ($w -le 0 -or $hh -le 0) { return }
    $bmp = New-Object System.Drawing.Bitmap($w, $hh)
    [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
    $bmp.Save((Join-Path (Resolve-Path $Out).Path $path))
    Write-Host "saved $path (${w}x${hh})"
  } catch { Write-Host "screenshot failed: $_" }
}
# The dialog: a visible "#32770" window titled $title, of process $procId.
function FindDialog($title, $procId, $proc) {
  $deadline = (Get-Date).AddSeconds(30)
  while ((Get-Date) -lt $deadline -and -not $proc.HasExited) {
    $h = [Fd]::FindWindowW('#32770', $title)
    if ($h -ne [IntPtr]::Zero -and [Fd]::IsWindowVisible($h)) {
      $owner = [uint32]0
      [void][Fd]::GetWindowThreadProcessId($h, [ref]$owner)
      if ($owner -eq $procId) { return $h }
      Write-Host ("a ""{0}"" dialog of another process ({1})" -f $title, $owner)
    }
    Start-Sleep -Milliseconds 200
  }
  [IntPtr]::Zero
}
# Whether the dialog $h has gone (or its app has).
function Closed($h, $proc) {
  $proc.HasExited -or -not [Fd]::IsWindow($h) -or -not [Fd]::IsWindowVisible($h)
}
function WaitClosed($h, $proc, $seconds) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $deadline) {
    if (Closed $h $proc) { return $true }
    Start-Sleep -Milliseconds 100
  }
  Closed $h $proc
}
# A control of the dialog by its control id (UIA's AutomationId) and window
# class, whatever control type UIA reports for it: through UIA, waiting up
# to ten seconds for the dialog to fill in, else by walking its windows.
# Returns @(element or $null, window handle).
function Control($dlg, $h, $ids, $class) {
  for ($i = 0; $i -lt 50; $i++) {
    foreach ($id in $ids) {
      $cond = $And::new([System.Windows.Automation.Condition[]]@(
          $P::new($A::AutomationIdProperty, "$id"), $P::new($A::ClassNameProperty, $class)))
      $e = $dlg.FindFirst($T::Descendants, $cond)
      if ($e -ne $null) { return , @($e, [IntPtr]$e.Current.NativeWindowHandle) }
      $w = [Fd]::Find($h, $class, $id)
      if ($w -ne [IntPtr]::Zero) {
        Write-Host ("UIA has no {0} {1}; its window 0x{2:x} by walking the dialog's" -f $class, $id, [int64]$w)
        return , @($null, $w)
      }
    }
    Start-Sleep -Milliseconds 200
  }
  , @($null, [IntPtr]::Zero)
}
# $pattern of $e, or of the element UIA makes for its window $w (where a
# client-side proxy can give a Win32 control its real type); $null if
# neither offers it.
function PatternOf($e, $w, $pattern) {
  foreach ($cand in @($e, $(if ($w -ne [IntPtr]::Zero) { try { $A::FromHandle($w) } catch { $null } }))) {
    if ($cand -eq $null) { continue }
    $pat = $null
    if ($cand.TryGetCurrentPattern($pattern, [ref]$pat)) {
      Write-Host ("  {0} on {1}" -f $pattern.ProgrammaticName, (Describe $cand))
      return $pat
    }
  }
  $null
}
# Put $path in the dialog's name box ("File name", or "Folder" when picking
# one): edit 1148 (in a combo box) in the open dialog, 1001 in the save
# dialog, 1152 in older layouts; any edit of the dialog otherwise.
function FillName($name, $dlg, $h, $path) {
  $found = Control $dlg $h @(1148, 1001, 1152) "Edit"
  $e = $found[0]; $w = $found[1]
  if ($e -eq $null -and $w -eq [IntPtr]::Zero) {
    $e = $dlg.FindFirst($T::Descendants, $P::new($A::ClassNameProperty, "Edit"))
    if ($e -ne $null) { $w = [IntPtr]$e.Current.NativeWindowHandle }
  }
  if ($e -eq $null -and $w -eq [IntPtr]::Zero) {
    Fail "${name}: no name box (an ""Edit"" window) in the dialog"
    $dlg.FindAll($T::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
      ForEach-Object { Write-Host ("  " + (Describe $_)) }
    return $false
  }
  Write-Host ("name box: {0}; window 0x{1:x} {2} id {3}" -f (Describe $e), [int64]$w, [Fd]::ClassOf($w), [Fd]::GetDlgCtrlID($w))
  $value = PatternOf $e $w $ValueP
  $how = $null
  if ($value -ne $null) {
    try { $value.SetValue($path); $how = "ValuePattern.SetValue" } catch { Write-Host "SetValue threw: $_" }
  }
  if ($how -eq $null -and $w -ne [IntPtr]::Zero) {
    if ([Fd]::SetText($w, $path)) { $how = "WM_SETTEXT" } else { Write-Host "WM_SETTEXT failed" }
  }
  $now = if ($w -ne [IntPtr]::Zero) { [Fd]::GetText($w) } elseif ($value -ne $null) { $value.Current.Value } else { "" }
  Write-Host "name box set through $how; it reads ""$now"""
  if ($now -ne $path) {
    Fail "${name}: the name box reads ""$now"" after setting ""$path"""
    return $false
  }
  $true
}
# Press the dialog's button with control id $id (1 = IDOK: Open, Save or
# Select Folder; 2 = IDCANCEL), each way in turn until the dialog closes.
function PressButton($name, $dlg, $h, $proc, $id) {
  $found = Control $dlg $h @($id) "Button"
  $e = $found[0]; $w = $found[1]
  Write-Host ("button {0}: {1}; window 0x{2:x}" -f $id, (Describe $e), [int64]$w)
  Write-Host ("foreground 0x{0:x}, the dialog 0x{1:x}" -f [int64][Fd]::GetForegroundWindow(), [int64]$h)
  $invoke = PatternOf $e $w $InvokeP
  if ($invoke -ne $null) {
    Write-Host "pressing through InvokePattern.Invoke"
    try { $invoke.Invoke() } catch { Write-Host "Invoke threw (the dialog may have closed first): $_" }
    if (WaitClosed $h $proc 5) { Write-Host "closed after Invoke"; return }
  }
  if ($w -ne [IntPtr]::Zero) {
    Write-Host "pressing through BM_CLICK"
    [void][Fd]::Click($w)
    if (WaitClosed $h $proc 5) { Write-Host "closed after BM_CLICK"; return }
  }
  Write-Host "pressing through WM_COMMAND $id to the dialog"
  [void][Fd]::Command($h, $id, $w)
  if (WaitClosed $h $proc 5) { Write-Host "closed after WM_COMMAND"; return }
  Write-Host "the dialog is still up after every way of pressing button $id"
}

# Drive the app's dialog: find it, put $path in it (unless cancelling) and
# press $action ("ok" or "cancel").
function Drive($name, $proc, $title, $path, $action) {
  $h = FindDialog $title $proc.Id $proc
  if ($h -eq [IntPtr]::Zero) {
    Fail "${name}: no ""$title"" dialog of the app within 30 s (exited=$($proc.HasExited))"
    return
  }
  Write-Host ("dialog 0x{0:x}" -f [int64]$h)
  # Let it finish laying out before a screenshot and a search.
  Start-Sleep -Milliseconds 800
  Shot $h "stipple-windows-filedialog-$name.png"
  $dlg = $A::FromHandle($h)
  Write-Host ("dialog element: " + (Describe $dlg))
  if ($action -ne "cancel") {
    if (-not (FillName $name $dlg $h $path)) { return }
    Shot $h "stipple-windows-filedialog-$name-filled.png"
  }
  $id = if ($action -eq "cancel") { 2 } else { 1 }
  PressButton $name $dlg $h $proc $id
  if (-not $proc.WaitForExit(20000)) {
    Fail "${name}: the app didn't exit within 20 s of pressing $action"
    $still = [Fd]::IsWindowVisible($h)
    Write-Host "dialog still visible: $still"
    if ($still) { Shot $h "stipple-windows-filedialog-$name-stuck.png" }
  }
}

# One run of the app (`filedialog $mode --window`), driven as above; returns
# what it printed.
function RunCase($name, $mode, $title, $path, $action) {
  Write-Host "=== $name ==="
  $log = Join-Path $Out "filedialog-$name.log"
  $err = Join-Path $Out "filedialog-$name.err"
  $proc = Start-Process -FilePath $Exe -ArgumentList $mode, '--window' -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError $err
  try {
    Drive $name $proc $title $path $action | Out-Null
  } catch {
    Fail "${name}: $_"
  } finally {
    if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
  }
  Start-Sleep -Milliseconds 300
  $text = "$(Get-Content -Raw -ErrorAction SilentlyContinue $log)$(Get-Content -Raw -ErrorAction SilentlyContinue $err)"
  Write-Host "--- app output ---"
  Write-Host $text
  $text
}
function Has($text, $line) { ($text -split "`r?`n") -icontains $line }
# The checks every run that chose something shares, and that a cancelled
# one printed NONE and no path.
function Chose($name, $printed, $path) {
  if (-not (Has $printed "PICKED: $path")) { Fail "${name}: the app didn't print PICKED: $path" }
  if (-not (Has $printed "filedialog: event loop exited")) { Fail "${name}: the app's event loop didn't exit" }
}
function Cancelled($name, $printed) {
  if (-not (Has $printed $none)) { Fail "${name}: the app didn't report NONE" }
  if (($printed -split "`r?`n") -match '^PICKED:') { Fail "${name}: the app printed a path" }
}

try {
  foreach ($case in $Cases) {
    switch ($case) {
      "open" {
        Chose "open" (RunCase "open" "open" "Pick a file" $pickPath "ok") $pickPath
      }
      "save" {
        $printed = RunCase "save" "save" "Save a file" $savePath "ok"
        Chose "save" $printed $savePath
        if (-not (Has $printed "WROTE: $($saved.Length) bytes")) { Fail "save: the app didn't write the file" }
        if (-not (Test-Path $savePath)) {
          Fail "save: no file at $savePath"
        } else {
          $got = [System.IO.File]::ReadAllText($savePath)
          if ($got -cne $saved) { Fail "save: $savePath holds ""$got"", not ""$saved""" } else { Write-Host "ok: $savePath holds what the app wrote" }
        }
      }
      "cancel" {
        Cancelled "cancel" (RunCase "cancel" "open" "Pick a file" $null "cancel")
      }
      "folder" {
        $printed = RunCase "folder" "folder" "Pick a folder" $folderPath "ok"
        Chose "folder" $printed $folderPath
        if (-not (Has $printed "ENTRY: in-the-folder.txt")) { Fail "folder: the app didn't list in-the-folder.txt" }
      }
      "folder-cancel" {
        Cancelled "folder-cancel" (RunCase "folder-cancel" "folder" "Pick a folder" $null "cancel")
      }
      default { Fail "no case ""$case"" (open, save, cancel, folder, folder-cancel)" }
    }
  }
} catch {
  Fail "the script stopped: $_"
}

if ($failures.Count -gt 0) {
  Write-Host "filedialog-windows: $($failures.Count) failure(s)"
  exit 1
}
Write-Host "filedialog-windows: passed ($($Cases -join ', '))"
exit 0

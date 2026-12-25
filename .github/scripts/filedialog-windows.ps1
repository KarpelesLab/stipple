# Drive Windows' own file dialogs (IFileOpenDialog / IFileSaveDialog) from
# outside the app, through UI Automation, as a user would: `filedialog
# <open|save> --window` opens the dialog from its window's event loop; this
# script finds the dialog (a "#32770" window of the app's process, titled as
# the app asked), puts a path in its "File name" box (ValuePattern.SetValue)
# and presses Open, Save or Cancel (InvokePattern; Enter or Escape if the
# button has no Invoke). Then it checks what the app printed: the path for
# Open, the path and the file written there for Save, NONE for Cancel.
#
#   .github\scripts\filedialog-windows.ps1 [-Exe <filedialog.exe>] [-Out <dir>]
#
# Each failure is a "::error::" line; the script exits 1 if there was one.
param(
  [string]$Exe = ".\target\release\examples\filedialog.exe",
  [string]$Out = "visual_output"
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $Out | Out-Null

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public struct FdRect { public int Left, Top, Right, Bottom; }
public static class Fd {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out FdRect r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
"@
[Fd]::SetProcessDPIAware() | Out-Null
# (PowerShell's names ignore case: no other variable here is $a, $c, $p, $t
# or $out.)
$A = [System.Windows.Automation.AutomationElement]
$T = [System.Windows.Automation.TreeScope]
$C = [System.Windows.Automation.ControlType]
$P = [System.Windows.Automation.PropertyCondition]
$And = [System.Windows.Automation.AndCondition]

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

$failures = @()
function Fail($what) {
  Write-Host "::error::filedialog-windows: $what"
  $script:failures += $what
}
function Describe($e) {
  try {
    $cur = $e.Current
    "{0} id=""{1}"" name=""{2}"" class=""{3}""" -f `
      ($cur.ControlType.ProgrammaticName -replace 'ControlType.', ''), $cur.AutomationId, $cur.Name, $cur.ClassName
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
# The first descendant of $root matching one of $conditions, waiting up to
# ten seconds for the dialog to fill in.
function FindIn($root, $conditions) {
  for ($i = 0; $i -lt 50; $i++) {
    foreach ($cond in $conditions) {
      $e = $root.FindFirst($T::Descendants, $cond)
      if ($e -ne $null) { return $e }
    }
    Start-Sleep -Milliseconds 200
  }
  $null
}
function Both($first, $second) {
  $And::new([System.Windows.Automation.Condition[]]@($first, $second))
}
function IdIs($id, $type) {
  Both ($P::new($A::AutomationIdProperty, $id)) ($P::new($A::ControlTypeProperty, $type))
}
# The dialog's command button with control id $id (1 = Open/Save, 2 = Cancel).
function DialogButton($dlg, $id) {
  FindIn $dlg @((IdIs $id ($C::Button)), (IdIs $id ($C::SplitButton)))
}
# Press $button through its Invoke pattern, or send $keys to the dialog.
function Press($dlg, $h, $button, $keys, $focus) {
  $invoke = $null
  if ($button -ne $null) {
    $pat = $null
    if ($button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pat)) { $invoke = $pat }
  }
  if ($invoke -ne $null) {
    Write-Host ("invoking " + (Describe $button))
    try { $invoke.Invoke() } catch { Write-Host "Invoke threw (the dialog may have closed first): $_" }
    return
  }
  Write-Host "no Invoke pattern on the button: sending $keys"
  [Fd]::SetForegroundWindow($h) | Out-Null
  if ($focus -ne $null) { try { $focus.SetFocus() } catch { Write-Host "SetFocus failed: $_" } }
  Start-Sleep -Milliseconds 300
  [System.Windows.Forms.SendKeys]::SendWait($keys)
}

# Drive the app's dialog: find it, type $path in it (unless cancelling) and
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
  $edit = $null
  if ($action -ne "cancel") {
    # "File name": edit 1148 (in a combo box) in the open dialog, 1001 in
    # the save dialog; by its name otherwise.
    $byName = Both ($P::new($A::NameProperty, "File name:")) ($P::new($A::ControlTypeProperty, $C::Edit))
    $edit = FindIn $dlg @((IdIs "1148" ($C::Edit)), (IdIs "1001" ($C::Edit)), $byName)
    if ($edit -eq $null) {
      Fail "${name}: no ""File name"" edit in the dialog"
      $dlg.FindAll($T::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
        ForEach-Object { Write-Host ("  " + (Describe $_)) }
      return
    }
    Write-Host ("file name edit: " + (Describe $edit))
    $value = $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $value.SetValue($path)
    $now = $value.Current.Value
    Write-Host "file name now ""$now"""
    if ($now -ne $path) { Fail "${name}: the File name box reads ""$now"" after setting ""$path""" }
  }
  $id = if ($action -eq "cancel") { "2" } else { "1" }
  $keys = if ($action -eq "cancel") { "{ESC}" } else { "{ENTER}" }
  $button = DialogButton $dlg $id
  if ($button -eq $null) { Write-Host "no button with control id $id" }
  Press $dlg $h $button $keys $edit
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

try {
  $printed = RunCase "open" "open" "Pick a file" $pickPath "ok"
  if (-not (Has $printed "PICKED: $pickPath")) { Fail "open: the app didn't print PICKED: $pickPath" }
  if (-not (Has $printed "filedialog: event loop exited")) { Fail "open: the app's event loop didn't exit" }

  $printed = RunCase "save" "save" "Save a file" $savePath "ok"
  if (-not (Has $printed "PICKED: $savePath")) { Fail "save: the app didn't print PICKED: $savePath" }
  if (-not (Has $printed "WROTE: $($saved.Length) bytes")) { Fail "save: the app didn't write the file" }
  if (-not (Test-Path $savePath)) {
    Fail "save: no file at $savePath"
  } else {
    $got = [System.IO.File]::ReadAllText($savePath)
    if ($got -cne $saved) { Fail "save: $savePath holds ""$got"", not ""$saved""" } else { Write-Host "ok: $savePath holds what the app wrote" }
  }

  $printed = RunCase "cancel" "open" "Pick a file" $null "cancel"
  if (-not (Has $printed "NONE: no file chosen (cancelled, or no dialog here)")) { Fail "cancel: the app didn't report NONE" }
  if (($printed -split "`r?`n") -match '^PICKED:') { Fail "cancel: the app printed a path" }
} catch {
  Fail "the script stopped: $_"
}

if ($failures.Count -gt 0) {
  Write-Host "filedialog-windows: $($failures.Count) failure(s)"
  exit 1
}
Write-Host "filedialog-windows: open, save and cancel passed"
exit 0

# The control patterns and events of a running Stipple window (touchdemo),
# through the .NET UI Automation client from this process, as Narrator and
# NVDA use them: the field's Value (read and set) and Text (its document
# range), the "Remember" checkbox's Toggle, the list's and the strip's
# Scroll (to an end and back a page), a row's ScrollItem, and the events a
# tree swap raises: property changes (ToggleState, Name, Value) and
# structure changes, with the toast a tap on "Row 2" raises appearing in the
# tree. UIA's notification event (what announces the toast) has no .NET
# client API, so only the toast's element is checked here; NVDA's script
# listens for its speech.
#
# With -ScrollBars it checks touchdemo's scroll bars instead, in an app of
# its own: the list's vertical ScrollBar's RangeValue (its numbers, then
# SetValue to the maximum and to the middle, Value read back each time),
# the list really moving (the app's offset, a row's BoundingRectangle and
# the list's ScrollPattern percent) and the bar's RangeValue.Value
# property-changed event; then the strip of chips' horizontal ScrollBar the
# same way (SetValue to its maximum and to the middle: the app's strip
# offset, "Chip 11" moving left and back by half, the strip's
# HorizontalScrollPercent, the event). CI runs it in a step of its own ("UI
# Automation scroll bars' range actions" in .github/workflows/visual.yml),
# required.
#
# With -Table it checks a table that scrolls both ways (tabledemo, -Exe
# naming it): its DataGrid's Scroll pattern is horizontally and vertically
# scrollable, SetScrollPercent(100, NoScroll) scrolls its columns to the
# end (the last column's header comes in, the frozen "#" stays put, the
# HorizontalScrollPercent reads 100 and its property-changed event comes),
# Scroll(LargeDecrement, NoAmount) pages back; its sideways ScrollBar's
# SetValue to the maximum and to the middle moves the columns there.
param(
  [string]$Exe = ".\target\release\examples\touchdemo.exe",
  [string]$Out = "visual_output",
  [string]$Title = "Stipple Touch",
  [switch]$ScrollBars,
  [switch]$Table
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$part = if ($Table) { "uia-table" } elseif ($ScrollBars) { "uia-scrollbars" } else { "uia-patterns" }
$log = Join-Path $Out "$part-app.log"
$proc = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput $log `
  -RedirectStandardError (Join-Path $Out "$part-app.err")

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName WindowsBase
# Event handlers that only count (UIA calls them on its own threads, where a
# PowerShell script block has no runspace).
Add-Type -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase @"
using System;
using System.Runtime.InteropServices;
using System.Windows.Automation;
public static class Seen {
  public static int Properties, Structure, Ranges, Sideways;
  public static string Last = "", LastRange = "", LastSideways = "";
  public static void OnProperty(object s, AutomationPropertyChangedEventArgs e) {
    System.Threading.Interlocked.Increment(ref Properties);
    Last = e.Property.ProgrammaticName + "=" + e.NewValue;
    if (e.Property == RangeValuePattern.ValueProperty) {
      LastRange = "" + e.NewValue;
      System.Threading.Interlocked.Increment(ref Ranges);
    }
    if (e.Property == ScrollPattern.HorizontalScrollPercentProperty) {
      LastSideways = "" + e.NewValue;
      System.Threading.Interlocked.Increment(ref Sideways);
    }
  }
  // Which kinds came (ChildAdded, ChildrenInvalidated, ...), for the log.
  static readonly System.Collections.Generic.List<string> Kinds = new System.Collections.Generic.List<string>();
  public static void OnStructure(object s, StructureChangedEventArgs e) {
    lock (Kinds) { Kinds.Add(e.StructureChangeType.ToString()); }
    System.Threading.Interlocked.Increment(ref Structure);
  }
  public static string KindsSince(int from) {
    lock (Kinds) {
      from = Math.Min(from, Kinds.Count);
      return string.Join(", ", Kinds.GetRange(from, Kinds.Count - from));
    }
  }
  // Subscribe here: Windows PowerShell 5.1 can't turn a static method
  // ([Seen]::OnProperty) into a delegate itself, C# can.
  public static void Watch(AutomationElement win, AutomationProperty[] props) {
    Automation.AddAutomationPropertyChangedEventHandler(win, TreeScope.Subtree,
      new AutomationPropertyChangedEventHandler(OnProperty), props);
    Automation.AddStructureChangedEventHandler(win, TreeScope.Subtree,
      new StructureChangedEventHandler(OnStructure));
  }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern IntPtr FindWindowW(string cls, string title);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
"@
$A = [System.Windows.Automation.AutomationElement]
$T = [System.Windows.Automation.TreeScope]
$C = [System.Windows.Automation.ControlType]

$failures = @()
function Check($ok, $what) {
  if ($ok) { Write-Host "ok: $what" } else { Write-Host "FAILED: $what"; $script:failures += $what }
}
function Logged($pattern) { Select-String -Path $log -Pattern $pattern -Quiet }
function Await-Log($pattern, [int]$tries = 20) {
  for ($i = 0; $i -lt $tries; $i++) {
    if (Logged $pattern) { return $true }
    Start-Sleep -Milliseconds 250
  }
  $false
}
function FindWindow() {
  for ($i = 0; $i -lt 40; $i++) {
    if ($Title) {
      [IntPtr]$h = [Seen]::FindWindowW([NullString]::Value, $Title)
    } else {
      # No title given: the process's main window.
      $proc.Refresh()
      [IntPtr]$h = $proc.MainWindowHandle
    }
    $owner = [uint32]0
    if ($h -ne [IntPtr]::Zero) { [void][Seen]::GetWindowThreadProcessId($h, [ref]$owner) }
    if ($h -ne [IntPtr]::Zero -and $owner -eq $proc.Id) { return $A::FromHandle($h) }
    Start-Sleep -Milliseconds 500
  }
  $null
}
# The first element under the window of control type $type whose name
# matches $name, found afresh (the app rebuilds its tree; an element got
# before reads the tree it came from).
function Find($type, $name = '.*') {
  $cond = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $type)
  $all = $script:win.FindAll($T::Descendants, $cond)
  foreach ($e in $all) { if ($e.Current.Name -match $name) { return $e } }
  $null
}
function Pattern($e, $p) {
  $out = $null
  if ($e -ne $null -and $e.TryGetCurrentPattern($p, [ref]$out)) { return $out }
  $null
}
# The scroll panes: the list (vertical) and the strip (sideways).
function Pane([bool]$horizontal) {
  $cond = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $C::Pane)
  foreach ($e in $script:win.FindAll($T::Descendants, $cond)) {
    $s = Pattern $e ([System.Windows.Automation.ScrollPattern]::Pattern)
    if ($s -eq $null) { continue }
    if ($horizontal -and $s.Current.HorizontallyScrollable) { return $e }
    if (-not $horizontal -and $s.Current.VerticallyScrollable) { return $e }
  }
  $null
}

function PatternChecks {
  # The field: Value and Text.
  $field = Find $C::Edit
  $value = Pattern $field ([System.Windows.Automation.ValuePattern]::Pattern)
  Check ($value -ne $null) "the field has the Value pattern"
  if ($value -ne $null) {
    Write-Host "uia: the field's Value is '$($value.Current.Value)', name '$($field.Current.Name)'"
    $value.SetValue("uia")
    Check (Await-Log '^touchdemo: text "uia"') "SetValue('uia') reached the field: the app logged its text"
    Start-Sleep -Milliseconds 300
    $field = Find $C::Edit
    $value = Pattern $field ([System.Windows.Automation.ValuePattern]::Pattern)
    Check ($value -ne $null -and $value.Current.Value -eq "uia") "the field's Value reads 'uia' again"
    $text = Pattern $field ([System.Windows.Automation.TextPattern]::Pattern)
    Check ($text -ne $null) "the field has the Text pattern"
    if ($text -ne $null) {
      $doc = $text.DocumentRange.GetText(-1)
      Check ($doc -eq "uia") "its DocumentRange reads 'uia' (got '$doc')"
      $sel = $text.GetSelection()
      Check ($sel.Length -eq 1) "GetSelection gives one range (the caret)"

      # Keep the script ASCII for Windows PowerShell 5.1. A reader should
      # reach the joined firefighter and the accented letter in two steps.
      $joined = [char]::ConvertFromUtf32(0x1f469) + [char]0x200d + [char]::ConvertFromUtf32(0x1f692)
      $accent = "e" + [char]0x301
      $sample = "a" + $joined + $accent + "z"
      $value.SetValue($sample)
      for ($i = 0; $i -lt 20; $i++) {
        Start-Sleep -Milliseconds 250
        $text = Pattern (Find $C::Edit) ([System.Windows.Automation.TextPattern]::Pattern)
        if ($text -ne $null -and $text.DocumentRange.GetText(-1).Equals($sample)) { break }
      }
      Check ($i -lt 20) "the document contains the original emoji sequence and combining accent"
      if ($i -lt 20) {
        $unit = [System.Windows.Automation.Text.TextUnit]::Character
        $r = $text.DocumentRange
        $r.ExpandToEnclosingUnit($unit)
        Check ($r.Move($unit, 1) -eq 1 -and $r.GetText(-1).Equals($joined)) "one Character reaches the whole firefighter"
        Check ($r.Move($unit, 1) -eq 1 -and $r.GetText(-1).Equals($accent)) "the next Character includes the accent"
      }
    }
  }

  # The checkbox: Toggle.
  $box = Find $C::CheckBox '^Remember$'
  $toggle = Pattern $box ([System.Windows.Automation.TogglePattern]::Pattern)
  Check ($toggle -ne $null) "a CheckBox 'Remember' with the Toggle pattern"
  if ($toggle -ne $null) {
    Check ($toggle.Current.ToggleState -eq 'Off') "it starts Off"
    $before = [Seen]::Properties
    $toggle.Toggle()
    Check (Await-Log '^touchdemo: remember on') "Toggle reached the app: 'remember on'"
    Start-Sleep -Milliseconds 300
    $toggle = Pattern (Find $C::CheckBox '^Remember$') ([System.Windows.Automation.TogglePattern]::Pattern)
    Check ($toggle -ne $null -and $toggle.Current.ToggleState -eq 'On') "it reads On again"
    Check ([Seen]::Properties -gt $before) "a property-changed event came (last: $([Seen]::Last))"
  }

  # The list of rows: Scroll to the end, a page back, then Row 0 into view.
  $pane = Pane $false
  $scroll = Pattern $pane ([System.Windows.Automation.ScrollPattern]::Pattern)
  Check ($scroll -ne $null) "a vertically scrollable Pane (the list)"
  if ($scroll -ne $null) {
    Write-Host "uia: list scroll $($scroll.Current.VerticalScrollPercent)% (view $($scroll.Current.VerticalViewSize)%)"
    $scroll.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, 100)
    Check (Await-Log '^touchdemo: scrolled to [1-9]') "SetScrollPercent(100) scrolled the list"
    Start-Sleep -Milliseconds 300
    $scroll = Pattern (Pane $false) ([System.Windows.Automation.ScrollPattern]::Pattern)
    Check ($scroll -ne $null -and $scroll.Current.VerticalScrollPercent -gt 99) "the list reads 100% again"
    $row0 = Find $C::Button '^Row 0$'
    $item = Pattern $row0 ([System.Windows.Automation.ScrollItemPattern]::Pattern)
    Check ($item -ne $null) "'Row 0' has the ScrollItem pattern"
    if ($item -ne $null) {
      $item.ScrollIntoView()
      Check (Await-Log '^touchdemo: scrolled to 0$') "ScrollIntoView on 'Row 0' scrolled back to the top"
    }
  }
  $strip = Pattern (Pane $true) ([System.Windows.Automation.ScrollPattern]::Pattern)
  Check ($strip -ne $null) "a sideways scrollable Pane (the strip of chips)"
  if ($strip -ne $null) {
    $strip.Scroll([System.Windows.Automation.ScrollAmount]::LargeIncrement, [System.Windows.Automation.ScrollAmount]::NoAmount)
    Check (Await-Log '^touchdemo: strip scrolled to [1-9]') "Scroll(LargeIncrement) moved the strip"
  }

  # A toast: invoking "Row 2" raises one; it appears in the tree (a
  # structure change on the window).
  Start-Sleep -Milliseconds 300
  $row2 = Find $C::Button '^Row 2$'
  $invoke = Pattern $row2 ([System.Windows.Automation.InvokePattern]::Pattern)
  Check ($invoke -ne $null) "'Row 2' has the Invoke pattern"
  if ($invoke -ne $null) {
    $before = [Seen]::Structure
    $invoke.Invoke()
    Check (Await-Log '^touchdemo: toast "Row 2 tapped"') "the app raised the toast"
    $toast = $null
    for ($i = 0; $i -lt 20 -and $toast -eq $null; $i++) {
      Start-Sleep -Milliseconds 250
      $cond = New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, "Row 2 tapped")
      $toast = $win.FindFirst($T::Descendants, $cond)
    }
    Check ($toast -ne $null) "the toast 'Row 2 tapped' is in the tree"
    Check ([Seen]::Structure -gt $before) "a structure-changed event came ($([Seen]::Structure - $before): $([Seen]::KindsSince($before)))"
    Write-Host "note: UIA's notification event (the toast's announcement) has no .NET client API; NVDA's script listens for it"
  }
}

# The first scroll bar of that orientation, found afresh (the list's
# vertical one; the strip's, or the table's, horizontal one).
function Bar([bool]$horizontal) {
  $want = if ($horizontal) { [System.Windows.Automation.OrientationType]::Horizontal } else { [System.Windows.Automation.OrientationType]::Vertical }
  $cond = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $C::ScrollBar)
  foreach ($e in $script:win.FindAll($T::Descendants, $cond)) {
    if ($e.Current.Orientation -eq $want) { return $e }
  }
  $null
}
# The list's vertical scroll bar, found afresh, and its RangeValue pattern.
function VerticalBar() { Bar $false }
function RangeOf($bar) { Pattern $bar ([System.Windows.Automation.RangeValuePattern]::Pattern) }
# The offset the app last logged ("touchdemo: scrolled to N", or the
# strip's "touchdemo: strip scrolled to N"), or -1.
function LoggedOffset([string]$what = 'scrolled to') {
  $m = Select-String -Path $log -Pattern "^touchdemo: $what (\d+)$" | Select-Object -Last 1
  if ($m -eq $null) { return -1 }
  [double]$m.Matches[0].Groups[1].Value
}
# Wait for the app to log an offset within a pixel of $want.
function Await-Offset([double]$want, [string]$what = 'scrolled to') {
  for ($i = 0; $i -lt 40; $i++) {
    if ([math]::Abs((LoggedOffset $what) - $want) -le 1) { return $true }
    Start-Sleep -Milliseconds 250
  }
  $false
}
function RowTop($name) {
  $row = Find $C::Button "^$name$"
  if ($row -eq $null) { return [double]::NaN }
  $row.Current.BoundingRectangle.Top
}
function ChipLeft($name) {
  $chip = Find $C::Button "^$name$"
  if ($chip -eq $null) { return [double]::NaN }
  $chip.Current.BoundingRectangle.Left
}

# The list's scroll bar, set through RangeValue.
function ScrollBarChecks {
  $bar = VerticalBar
  $range = RangeOf $bar
  Check ($range -ne $null) "a vertical ScrollBar (the list's) with the RangeValue pattern"
  if ($range -eq $null) { return }
  $r = $range.Current
  Write-Host "uia: the list's bar: Value $($r.Value) in $($r.Minimum)..$($r.Maximum), SmallChange $($r.SmallChange), LargeChange $($r.LargeChange), IsReadOnly $($r.IsReadOnly)"
  $max = $r.Maximum
  Check ($r.Minimum -eq 0 -and $max -gt 0 -and $r.Value -eq 0) "it ranges from 0 to its largest offset ($max), at 0"
  Check ($r.SmallChange -gt 0 -and $r.LargeChange -gt $r.SmallChange -and -not $r.IsReadOnly) "a line and a page as its changes, settable"
  $pane = Pane $false
  Check ($pane -ne $null) "the list is a vertically scrollable Pane beside it"
  $top0 = RowTop "Row 29"
  Write-Host "uia: Row 29's top at $top0"

  # SetValue to the end, then to the middle: each time the app scrolls
  # there, the bar reads it back, the list's ScrollPattern percent follows
  # and Row 29 moves by as much.
  $moves = @()
  $was = 0.0
  $top = $top0
  foreach ($step in @(@{ Want = $max; Percent = 100; What = "the maximum" }, @{ Want = $max / 2; Percent = 50; What = "the middle" })) {
    $want = $step.Want
    $before = [Seen]::Ranges
    $range = RangeOf (VerticalBar)
    try {
      $range.SetValue($want)
      $set = $true
    } catch {
      $set = $false
      Write-Host "uia: SetValue($want) threw: $($_.Exception.Message)"
    }
    Check $set "SetValue($want), $($step.What), is taken"
    Check (Await-Offset $want) "the app scrolled the list to $([math]::Round($want)) (logged $(LoggedOffset))"
    Start-Sleep -Milliseconds 500
    $range = RangeOf (VerticalBar)
    $value = if ($range -eq $null) { -1 } else { $range.Current.Value }
    Check ([math]::Abs($value - $want) -le 1) "the bar's Value reads $value again (asked $want)"
    $scroll = Pattern (Pane $false) ([System.Windows.Automation.ScrollPattern]::Pattern)
    $percent = if ($scroll -eq $null) { -1 } else { $scroll.Current.VerticalScrollPercent }
    Check ([math]::Abs($percent - $step.Percent) -le 1) "the list's VerticalScrollPercent reads $percent ($($step.Percent) wanted)"
    $now = RowTop "Row 29"
    $moves += , @(($top - $now), ($want - $was))
    Write-Host "uia: Row 29's top at $now (moved $($top - $now) on screen for $($want - $was) logical pixels)"
    for ($i = 0; $i -lt 20 -and [Seen]::Ranges -le $before; $i++) { Start-Sleep -Milliseconds 250 }
    Check ([Seen]::Ranges -gt $before) "a RangeValue.Value property-changed event came (last: $([Seen]::LastRange))"
    $top = $now
    $was = $want
  }
  # The rows moved with the bar: up by its whole range first, then back
  # down by half of it, on screen as many physical pixels per logical one
  # (the window's scale) each time.
  $down = $moves[0][0]
  $back = $moves[1][0]
  Check ($down -gt 0) "Row 29 moved up as the bar went to the maximum ($down)"
  Check ($down -gt 0 -and $back -lt 0 -and [math]::Abs(-$back / $down - 0.5) -lt 0.05) "it moved back down by half as much as the bar went to the middle ($back of $down)"

  # A value past the end is refused (ArgumentOutOfRange / E_INVALIDARG).
  $range = RangeOf (VerticalBar)
  $refused = $false
  try { $range.SetValue($max + 50) } catch { $refused = $true; Write-Host "uia: SetValue($($max + 50)) refused: $($_.Exception.GetType().Name)" }
  Check $refused "SetValue past the maximum is refused"
}

# The strip of chips' horizontal scroll bar, set through RangeValue the
# same way: to its maximum, then to the middle.
function SidewaysBarChecks {
  $range = RangeOf (Bar $true)
  Check ($range -ne $null) "a horizontal ScrollBar (the strip's) with the RangeValue pattern"
  if ($range -eq $null) { return }
  $r = $range.Current
  Write-Host "uia: the strip's bar: Value $($r.Value) in $($r.Minimum)..$($r.Maximum), SmallChange $($r.SmallChange), LargeChange $($r.LargeChange)"
  $max = $r.Maximum
  Check ($r.Minimum -eq 0 -and $max -gt 0 -and $r.Value -eq 0 -and -not $r.IsReadOnly) "it ranges from 0 to the strip's largest offset ($max), at 0, settable"
  $left0 = ChipLeft "Chip 11"
  Write-Host "uia: Chip 11's left at $left0"
  $moves = @()
  $was = 0.0
  $left = $left0
  foreach ($step in @(@{ Want = $max; Percent = 100; What = "the maximum" }, @{ Want = $max / 2; Percent = 50; What = "the middle" })) {
    $want = $step.Want
    $before = [Seen]::Ranges
    $range = RangeOf (Bar $true)
    try {
      $range.SetValue($want)
      $set = $true
    } catch {
      $set = $false
      Write-Host "uia: SetValue($want) on the strip's bar threw: $($_.Exception.Message)"
    }
    Check $set "SetValue($want), $($step.What), on the strip's bar is taken"
    Check (Await-Offset $want 'strip scrolled to') "the app scrolled the strip to $([math]::Round($want)) (logged $(LoggedOffset 'strip scrolled to'))"
    Start-Sleep -Milliseconds 500
    $range = RangeOf (Bar $true)
    $value = if ($range -eq $null) { -1 } else { $range.Current.Value }
    Check ([math]::Abs($value - $want) -le 1) "the strip's bar reads $value again (asked $want)"
    $scroll = Pattern (Pane $true) ([System.Windows.Automation.ScrollPattern]::Pattern)
    $percent = if ($scroll -eq $null) { -1 } else { $scroll.Current.HorizontalScrollPercent }
    Check ([math]::Abs($percent - $step.Percent) -le 1) "the strip's HorizontalScrollPercent reads $percent ($($step.Percent) wanted)"
    $now = ChipLeft "Chip 11"
    $moves += , @(($left - $now), ($want - $was))
    Write-Host "uia: Chip 11's left at $now (moved $($left - $now) on screen for $($want - $was) logical pixels)"
    for ($i = 0; $i -lt 20 -and [Seen]::Ranges -le $before; $i++) { Start-Sleep -Milliseconds 250 }
    Check ([Seen]::Ranges -gt $before) "a RangeValue.Value property-changed event came from the strip's bar (last: $([Seen]::LastRange))"
    $left = $now
    $was = $want
  }
  $out = $moves[0][0]
  $back = $moves[1][0]
  Check ($out -gt 0) "Chip 11 moved left as the bar went to the maximum ($out)"
  Check ($out -gt 0 -and $back -lt 0 -and [math]::Abs(-$back / $out - 0.5) -lt 0.05) "it moved back right by half as much as the bar went to the middle ($back of $out)"
}

# A column header's left edge, NaN when it isn't built (out of view).
function HeaderLeft($name) {
  $h = Find $C::HeaderItem "^$name$"
  if ($h -eq $null) { return [double]::NaN }
  $h.Current.BoundingRectangle.Left
}
function GridScroll() {
  Pattern (Find $C::DataGrid) ([System.Windows.Automation.ScrollPattern]::Pattern)
}
# Wait for the table's HorizontalScrollPercent to be within a point of
# $want; what it read last.
function Await-Sideways([double]$want) {
  $h = -2
  for ($i = 0; $i -lt 20; $i++) {
    $s = GridScroll
    if ($s -ne $null) { $h = $s.Current.HorizontalScrollPercent }
    if ([math]::Abs($h - $want) -le 1) { break }
    Start-Sleep -Milliseconds 250
  }
  $h
}

# A table scrolling both ways (tabledemo): its DataGrid's Scroll pattern
# both ways, then its sideways ScrollBar.
function TableChecks {
  $scroll = GridScroll
  Check ($scroll -ne $null) "a DataGrid (the table) with the Scroll pattern"
  if ($scroll -eq $null) { return }
  $s = $scroll.Current
  Write-Host "uia: the table scrolls h=$($s.HorizontalScrollPercent) v=$($s.VerticalScrollPercent), view $($s.HorizontalViewSize)% x $($s.VerticalViewSize)%, scrollable $($s.HorizontallyScrollable) $($s.VerticallyScrollable)"
  Check ($s.HorizontallyScrollable -and $s.VerticallyScrollable) "it scrolls both ways"
  Check ($s.HorizontalScrollPercent -eq 0 -and $s.HorizontalViewSize -gt 0 -and $s.HorizontalViewSize -lt 100) "sideways at 0, part of its columns in view ($($s.HorizontalViewSize)%)"
  $v0 = $s.VerticalScrollPercent
  $number0 = HeaderLeft "#"
  $name0 = HeaderLeft "Name"
  Check ([double]::IsNaN((HeaderLeft "Checksum"))) "the last column (Checksum) isn't built, out of view"
  Write-Host "uia: headers: # at $number0, Name at $name0"

  # SetScrollPercent(100, NoScroll): the columns to the end, rows left.
  $before = [Seen]::Sideways
  $scroll.SetScrollPercent(100, [System.Windows.Automation.ScrollPattern]::NoScroll)
  $h = Await-Sideways 100
  Check ([math]::Abs($h - 100) -le 1) "SetScrollPercent(100, NoScroll) scrolled its columns to the end: HorizontalScrollPercent $h"
  $v = (GridScroll).Current.VerticalScrollPercent
  Check ([math]::Abs($v - $v0) -le 0.5) "its rows stayed (VerticalScrollPercent $v, was $v0)"
  $last = HeaderLeft "Checksum"
  $number = HeaderLeft "#"
  $name = HeaderLeft "Name"
  Write-Host "uia: headers: # at $number, Name at $name, Checksum at $last"
  Check (-not [double]::IsNaN($last)) "the last column's header (Checksum) came into view"
  Check ($number -eq $number0) "the frozen # column stayed put ($number, was $number0)"
  Check ([double]::IsNaN($name) -or $name -lt $name0) "the Name column moved left or out of view ($name, was $name0)"
  for ($i = 0; $i -lt 20 -and [Seen]::Sideways -le $before; $i++) { Start-Sleep -Milliseconds 250 }
  Check ([Seen]::Sideways -gt $before) "a HorizontalScrollPercent property-changed event came (last: $([Seen]::LastSideways))"

  # Scroll(LargeDecrement, NoAmount): a page back sideways.
  (GridScroll).Scroll([System.Windows.Automation.ScrollAmount]::LargeDecrement, [System.Windows.Automation.ScrollAmount]::NoAmount)
  Start-Sleep -Milliseconds 500
  $h = (GridScroll).Current.HorizontalScrollPercent
  Check ($h -ge 0 -and $h -lt 99) "Scroll(LargeDecrement, NoAmount) paged its columns back: HorizontalScrollPercent $h"

  # Its sideways ScrollBar: SetValue to the maximum, then the middle.
  $range = RangeOf (Bar $true)
  Check ($range -ne $null) "a horizontal ScrollBar (the table's) with the RangeValue pattern"
  if ($range -eq $null) { return }
  $max = $range.Current.Maximum
  Write-Host "uia: the table's sideways bar: Value $($range.Current.Value) in $($range.Current.Minimum)..$max"
  $lefts = @()
  foreach ($step in @(@{ Want = $max; Percent = 100; What = "the maximum" }, @{ Want = $max / 2; Percent = 50; What = "the middle" })) {
    $want = $step.Want
    $before = [Seen]::Ranges
    $range = RangeOf (Bar $true)
    try {
      $range.SetValue($want)
      $set = $true
    } catch {
      $set = $false
      Write-Host "uia: SetValue($want) on the table's bar threw: $($_.Exception.Message)"
    }
    Check $set "SetValue($want), $($step.What), on the table's sideways bar is taken"
    $h = Await-Sideways $step.Percent
    Check ([math]::Abs($h - $step.Percent) -le 1) "its columns scrolled there: HorizontalScrollPercent $h ($($step.Percent) wanted)"
    $range = RangeOf (Bar $true)
    $value = if ($range -eq $null) { -1 } else { $range.Current.Value }
    Check ([math]::Abs($value - $want) -le 1) "the table's bar reads $value again (asked $want)"
    for ($i = 0; $i -lt 20 -and [Seen]::Ranges -le $before; $i++) { Start-Sleep -Milliseconds 250 }
    Check ([Seen]::Ranges -gt $before) "a RangeValue.Value property-changed event came from the table's bar (last: $([Seen]::LastRange))"
    $lefts += , (HeaderLeft "Kind")
  }
  Write-Host "uia: the Kind header's left at the end, then the middle: $($lefts -join ', ')"
  Check ([double]::IsNaN($lefts[0]) -or $lefts[1] -gt $lefts[0]) "the columns moved back right as the bar went to the middle"
}

try {
  $win = FindWindow
  if ($win -eq $null) { throw "no '$Title' window for process $($proc.Id) through UIA" }
  Start-Sleep -Seconds 2
  $props = @(
    [System.Windows.Automation.TogglePattern]::ToggleStateProperty,
    [System.Windows.Automation.ValuePattern]::ValueProperty,
    $A::NameProperty,
    [System.Windows.Automation.ScrollPattern]::VerticalScrollPercentProperty,
    [System.Windows.Automation.ScrollPattern]::HorizontalScrollPercentProperty,
    [System.Windows.Automation.RangeValuePattern]::ValueProperty
  )
  [Seen]::Watch($win, [System.Windows.Automation.AutomationProperty[]]$props)
  if ($Table) {
    TableChecks
  } elseif ($ScrollBars) {
    ScrollBarChecks
    SidewaysBarChecks
  } else {
    PatternChecks
  }
}
finally {
  [System.Windows.Automation.Automation]::RemoveAllEventHandlers()
  Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 1
  Write-Host "=== app log ==="
  Get-Content $log -ErrorAction SilentlyContinue | Select-Object -Last 30
}
$what = if ($Table) { "UIA table scroll checks" } elseif ($ScrollBars) { "UIA scroll bar checks" } else { "UIA pattern checks" }
if ($failures.Count -gt 0) { throw "$what failed: $($failures -join '; ')" }
Write-Host "$what passed"

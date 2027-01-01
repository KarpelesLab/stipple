# Accessibility

Stipple draws every control itself, so the operating system can't see them on
its own. Each frame, the `App` builds an accessibility tree from the layout
(`stipple::core::AccessNode`: who each node is, roles, names, bounds, focus, selected / checked /
expanded state, a text field's caret and selection, which element labels
a field, where a scroll container is scrolled, a slider's or a progress
bar's value along its range, a table's size and each cell's place in it,
and how text is drawn), maps it to the platform
layer's neutral (crate-internal) `A11yNode` tree, and gives it to the window,
whose backend exposes it to the platform's accessibility API.
`App::accessibility_tree()` returns the tree for tests.

| Platform | What the tree reaches | Checked in CI from another process |
| --- | --- | --- |
| Windows | UI Automation: a hand-built provider per node | yes, `System.Windows.Automation` |
| macOS | NSAccessibility: an `NSAccessibilityElement` per node | yes if the runner allows the AX API (see below) |
| iOS | UIAccessibility: a `UIAccessibilityElement` per node | yes, an XCUITest runner |
| Android | an `AccessibilityNodeProvider`, a virtual view per node | yes, an accessibility service, and `uiautomator` |
| Web | an ARIA overlay | in-page, from headless Chrome |
| Linux (X11, Wayland) | AT-SPI: an object per node, registered with the registry | yes, a pyatspi client (X11); sway and Orca required too |

None of these has been tried with a screen reader by a person. What CI
does, on each platform where it can, is read and drive the app from
**another process**, through the same channel the screen reader uses, and on
four of them it also runs **the screen reader itself** and checks what it
says or does:

| Screen reader | CI job / step | Status |
| --- | --- | --- |
| NVDA (Windows) | `screen-reader-windows` | passing in CI; required |
| VoiceOver (macOS) | `visual-macos`, *Screen reader (VoiceOver)* | passing in CI; required |
| TalkBack (Android) | `visual-android` (API 34) | passing in CI; required |
| Orca (Linux) | `a11y-dbus` (see [Linux](#linux)) | passing in CI; required |
| Narrator, JAWS, VoiceOver on iOS | none | not tried |

The rest of this page says what each check proves, and what it doesn't.

## Identity

Every node says who it is (`AccessNode::identity`, an `ElementKey`): its
element's identity, the one its [states and transitions](animation.md#element-identity)
follow. That is the element's `key` (`Element::key(k)`, so a node keyed
`k` has `ElementKey::new(k)`), else its path below its nearest keyed
element. It is the same in every frame while the element is there, however
the nodes around it change, and no two nodes of a tree share one:

- a node that isn't an element of its own takes one made from its
  element's: a scroll container's scroll bars (its vertical bar one part
  of it, its horizontal bar another);
- a node laid out from an element the app didn't build (a modal's scrim)
  takes one from its place under its parent;
- the root is always the window, whatever its first element is (the main
  tree, or the node that holds the layers while a menu or a dialog is
  open, which puts the main tree a level down);
- two elements given one key: the first keeps it, the second gets another
  made from it.

**Key the rows of a list that changes above the one in view** (a chat
getting a message at the top, a feed refreshing, rows reordered): an
unkeyed row is known by its place, so a row inserted above it makes it
another node, to the app's states as to a screen reader. Keyed by its
item's id, the row is the same node wherever it moves.

**The keyboard focus is the node's too.** After each build the app finds
the focused element again by its identity, so the node a screen reader
was told is focused stays focused when rows come in above it, and a keyed
one that goes takes the focus with it (nothing is focused, rather than the
node now in its place). See [Keyboard focus](#keyboard-focus).

Every bridge names its elements by identity and acts on it:

| Platform | What the identity is | |
| --- | --- | --- |
| Windows | the runtime id (`[UiaAppendRuntimeId, high, low]`) | the same in every provider tree while the node lives |
| macOS | the `NSAccessibilityElement` | the same object while the node lives, its properties set again from the node |
| iOS | the `UIAccessibilityElement` | likewise; VoiceOver's cursor stays on it |
| Android | the virtual view id | kept while the node lives; an id that went isn't given again until every other one has been |
| Linux | the object path, `…/w{window}_{identity in hex}` | a path a client holds names that node or none |
| Web | the overlay's element | kept while the node lives, moved where the node is |

**A screen reader's request goes to the node it named, in the tree of the
frame shown when it is delivered**, wherever that node is then: a press
(and the focus a press gives), a value set, a text or a selection
replaced, a slider stepped, a container scrolled a page or a node scrolled
into view. A row inserted above it in between doesn't send the press to
the row now in its place. So does a read: a UIA client holding an
element from an earlier provider tree reads its properties, its patterns'
properties and its neighbours from the node of its identity in the
window's current tree (where the node is now, as it is now), not from the
tree it got the element from. **A request on a node that is gone fails**
as the platform expects, rather than reaching a neighbour: UIA's property
reads, patterns and navigation return `UIA_E_ELEMENTNOTAVAILABLE`,
AppKit's and UIKit's calls `NO`, an
AT-SPI call on its path `UnknownObject` (and one whose node went before the
UI thread took its action `false`), an Android action on a gone id `false`
(one taken after it went does nothing), and a click on a removed overlay
element reaches nothing.

**Changes are paired by identity too.** UIA's property and structure
events, NSAccessibility's notifications and AT-SPI's events compare each
node with the node of its identity under the same parent: a row arriving
above others changes its list's children (UIA's `ChildrenInvalidated` on
the list and a `ChildAdded` from the row, AT-SPI's `children-changed:add`
at its index), and nothing of the rows it moved down; focus that stays on a node that moved isn't announced as
moving, nor a scroll or a slider's value as another node's.

`src/a11y_identity_tests.rs` checks it through an `App`: identities stay
equal across rebuilds, keyed and unkeyed, and across a message arriving at
the top of a chat; they are distinct with a key used twice and with scroll
bars; a press worked out for a row after a message came in above it reaches
that row (by its place it reached the row before it), one for a deleted row
fails; the change walk reports the arrival and not the rows it moved. Each
bridge's unit tests check its part (AT-SPI's paths, presses and events,
UIA's planned events, macOS's kept elements, iOS's items, Android's ids,
the overlay's JSON). In CI, `axprobe --identity` (macOS) holds "Row 3"'s
element while a press on "Row 2" raises a toast (an overlay, the window's
content a level down), then reads it again and presses it. Locally the
webdemo's "Save" element, held while a long press opened the counter's
menu, was still Save's after (the page script from before this kept it
for another node), and the touchdemo self-test and XCUITests (iOS
simulator) and the probe, fling and TalkBack checks (Android, API 33)
passed with the ids.

## Scrolling

A scroll container (`Element::scrollable`, which `widgets::scroll` and
`scroll_horizontal` make) carries where it is scrolled in its node
(`AccessNode::scroll`, an `AccessScroll`: the offset from its start, the
largest offset, the viewport's length, whether it scrolls sideways and
whether it runs right to left). A container that scrolls both ways (a
[`scroll_both`](widgets.md#scrolling-both-ways-and-grids) viewport, a table
wider than its view, a text view's long lines) carries its sideways
scrolling too, in `AccessNode::scroll_x` (its `scroll` being then the
vertical one). A list, tree or table takes the scroll (both, for a table
scrolling both ways) of the container that is its body, so the one
container isn't reported twice. Every platform exposes it, and every one
scrolls it the same way: a wheel at the container's middle, which the app
gives the innermost container under it that scrolls that way
(`platform::access`, shared by the bridges; `scroll_along_*_events` for
one axis of a container scrolling both ways):

| Platform | What a scroll container is | How a screen reader scrolls it |
| --- | --- | --- |
| Windows | a pane (or the list, or the table's DataGrid) with the Scroll pattern, its percent, view size and scrollability on each axis it scrolls on (both, for a table wider than its view) and a property change for each that moves; its items have ScrollItem | `SetScrollPercent`, `Scroll` (a page or a line; each axis it names), `ScrollIntoView` |
| macOS | an `AXScrollArea` (a list or a table keeps its role) with an `AXScrollBar` each way it overflows | a bar's `AXValue` (0 to 1), `AXIncrement` / `AXDecrement` |
| iOS | elements inside it | `accessibilityScroll:` (VoiceOver's three-finger swipe: up and down, or left and right on a container scrolling sideways or both ways), a page, with "Page N of M" |
| Android | a scrollable node | `ACTION_SCROLL_FORWARD` / `BACKWARD` (a page along its rows), and the directional `ACTION_SCROLL_UP` / `DOWN` / `LEFT` / `RIGHT` (API 23, as `ScrollView` and `HorizontalScrollView` offer them; a table's columns sideways), each offered only where it can go; `ACTION_SHOW_ON_SCREEN` on what's inside; `TYPE_VIEW_SCROLLED` when it moved, with its scroll x and y, their largest and (API 28) their deltas |
| Linux | a scroll pane (a list keeps its role) with `Value` (the offset; sideways, its horizontal scroll bar's) | `Action` "scroll forward" / "scroll backward", setting `Value.CurrentValue`, `Component.ScrollTo` on what's inside |
| Web | the overlay element, with the scroll in its data | focus moving to a control scrolled out of view brings it back |

A page is 80% of the viewport. Bringing a node into view
(`platform::access::reveal`) scrolls every container on the way down to it,
outermost first, by the least that shows it whole, each with a wheel over a
part of that container that shows and isn't an inner container scrolling
the same way; a container scrolling both ways (a wide table) scrolls down
then sideways, and a cell of a table
with frozen columns comes out beside them, not under them. **An activation or a focus on a node scrolled out of view
brings it into view first**, then clicks it where it then is (its middle,
within what the containers show): AT-SPI's "click" action and `GrabFocus`,
UIA's Invoke, Toggle, SelectionItem and ExpandCollapse, macOS's `AXPress`
on Stipple's own elements, Android's click, focus and select, and the web
overlay's click. Before, the click landed where the item was laid out,
outside the viewport, on whatever was drawn there (or outside the window).

**An activation is a press of the pointer** at the node's middle, not a
finger: a move there, a press and a release (iOS and Android then let the
pointer go, as a finger's tap ends). A list still gliding from a fling takes
it as a press of its row, where a finger landing on the list only stops it.
**Where the node is is worked out when the press is delivered** to the app,
from the tree of the frame on screen then, by the node's
[identity](#identity), so a list that moved on since the screen reader asked
(a fling's glide, an animation, rows arriving above it) is pressed where the
row is now, not where it was:

- **iOS**: an element's `accessibilityActivate` (VoiceOver's double tap),
  and a live button's `accessibilityActivateBlock` (iOS 17 and later),
  answer at once and press the node once the call returns, read from the
  tree of the frame shown then.
- **Android**: the node provider's `performAction` runs on Android's main
  thread, which only decides whether the action applies and hands the
  node's identity to the app's UI thread; that works out the press (and a
  slider's step or value, a page's scroll, `ACTION_SHOW_ON_SCREEN`) as it
  takes the action, from the tree of the frame it drew last. Worked out on
  the main thread, as it was, the press landed a frame or more behind a
  gliding list, often on the next row ([CI](#android) checks it).
- **Linux** (AT-SPI): the bridge's bus thread hands every action (`Action`'s
  "click" and pages, `GrabFocus`, `Value`, `Text` and `EditableText` edits,
  `ScrollTo`) to the UI thread as the node's identity and what to do, with
  the loop's wake; the UI thread works it out as it takes it, from the tree
  the window last handed over.
- **macOS** (`AXPress`) and **Windows** (UIA's Invoke, Toggle,
  SelectionItem, ExpandCollapse): AppKit and UIA call on the UI thread,
  which works the press out from the tree of the frame on screen (not the
  one the element or provider was made from) and delivers it in the same
  turn of its loop, before it draws another frame.
- **Web**: the overlay's click handler presses the node at once (the app
  takes the pointer events synchronously), from the tree of the frame on
  screen.

`src/a11y_relations_tests.rs` checks both halves: a press during a fling's
glide presses the row and the list glides on (a finger there only stops it),
and a press worked out from a frame before the list glided on lands on
another row, where one worked out from the frame shown when it is delivered
presses the row.

App tests (`src/a11y_scroll_tests.rs`, `src/a11y_relations_tests.rs`)
scroll a plain container a page, to its end and back to an item through the
events the bridges make, check the tree's offsets follow, and activate an
item laid out below its list in one delivery (the scroll, then the click):
the item's handler runs (a bare click at its middle misses it) and it is in
view after. iOS's `accessibilityActivate` (VoiceOver's double tap) goes
through it too, and VoiceOver's cursor landing on an element
(`accessibilityElementDidBecomeFocused`) scrolls it into view, as a
`UIScrollView` does for its subviews; its three-finger swipe still scrolls a
page (`accessibilityScroll:`).

## Items holding controls

A list item (`Role::ListItem`) or a table cell (`Role::Cell`) reads as one
node while its content is text: it absorbs it, and is named by its label
(`Element::a11y_label`), else by its own text (the first text outside the
controls in it). A `virtual_list` row of text and a `table` cell of text
read so.

Once its content holds something more (a button, a field, a check box, a
slider, a progress bar, a list of its own) the item exposes that content as
its children instead, as a `Row` does its cells: the controls and the text
beside them, through the plain groups that lay them out. It keeps its own
place, its position in its set (which `virtual_list` declares) and its
selection, and is named by its label only, its text being among its
children. So a plain `virtual_list` whose rows hold buttons (a row of cards,
a tile with a Share button) has each row's buttons in the tree, where screen
readers, `App::find` and `App::click` reach them:

```rust
let spec = VirtualList::fixed(3, 48.0).plain(true);
virtual_list(cx, &s.list, |s| &mut s.list, spec, |cx, row| {
    let i = row.index;
    Element::stack(Axis::Horizontal, vec![
        button(cx, format!("Open {i}")).on_tap(cx, |s: &mut S| s.taps += 1),
        button(cx, format!("Share {i}")).on_tap(cx, |s: &mut S| s.taps += 1),
    ])
});
// List → ListItem (1 of 3) → Button "Open 0", Button "Share 0"; …
assert!(app.click(Role::Button, "Open 1"));
```

Such an item is named by the element the row builder returns (or a `table`'s
cell builder): its `a11y_label` goes to the list item (or the cell) the
widget wraps it in, and the element no longer says it, so the row reads as
one named item holding its controls rather than an unnamed item holding a
named group. A selected row is then announced by its name on every platform.
A builder that returns one control (a button) keeps the label on the control,
and a row without a label is named as before, by its text:

```rust
virtual_list(cx, &s.list, |s| &mut s.list, spec, |cx, row| {
    let i = row.index;
    Element::stack(Axis::Horizontal, vec![
        button(cx, format!("Open {i}")).on_tap(cx, |s: &mut S| s.taps += 1),
        button(cx, format!("Share {i}")).on_tap(cx, |s: &mut S| s.taps += 1),
    ])
    .a11y_label(format!("Card {i}"))
});
// List → ListItem "Card 0" (1 of 3) → Button "Open 0", Button "Share 0"; …
assert!(app.find(Role::ListItem, "Card 1").is_some());
```

A tree item isn't one of these: its disclosure toggle is part of it (the
item expands and collapses itself), and it absorbs its content as before.

| Platform | An item holding controls |
| --- | --- |
| Windows (UIA) | a `ListItem` (SelectionItem, `PositionInSet` / `SizeOfSet`) whose children are its content; a cell holding controls is a `Custom` element (a cell of text stays `Text`), with GridItem and TableItem |
| macOS | an `AXRow` (a list item) or `AXCell` whose children are its content |
| Linux (AT-SPI) | a `list item` or `table cell` whose children are its content |
| Android | a virtual view (its `CollectionItemInfo` kept) whose children are its content's virtual views |
| iOS | no element of its own, as a container: its text and its controls are the elements (one spanning them would cover them from a finger exploring the row), the first of them reading the item's name before its own ("Card 1, Open 0"); a table's cell lookup answers with the first element in the cell |
| Web | a list any of whose items holds controls is an ARIA `list` of `listitem`s rather than a `listbox` of `option`s, whose children ARIA makes presentational (the row's buttons would be lost); a `listitem` has no `aria-selected` in ARIA, so a selectable list's rows holding controls don't say they are selected there |

`src/widgets/virtual_list_tests.rs` finds and clicks a plain row's button
(its item "2 of 3" as the bridges count it), keeps a plain row of text one named
item, and a selectable row's selection beside its button; `core::a11y`'s
unit tests cover items and cells, and the ARIA and iOS mappings have unit
tests of their own. A row labelled "Card 1" reading as that item, holding
its buttons, plain or selected (with its UIA Name and its `listitem` label on
the web), a `table` cell named by its labelled group, which elements give
their label up, and iOS reading the name with the first control are tested
too.

## Relations

The tree says how nodes relate (`AccessNode`, and `platform::access::relations`
works the relations out once for every bridge):

- **labelled-by / label-for**: a control names its caption with
  `Element::labelled_by(id)`, the caption having `Element::a11y_id(id)`.
- **controller-for / controlled-by**: `Element::controls(id)` names the
  element a control controls. A `select` and a `combo_box` control their
  open list (an id they give it), a `TabBar` with a `panel(id)` has its
  selected tab control that panel; an app marks others itself.
- **member-of**: radio buttons side by side under one parent (a column of
  `radio`s, `choice_chips`) are one group, each a member of it.
- **node-child-of / node-parent-of**: a tree item's parent item. `tree`
  gives each row its depth (`Element::a11y_level`, 1 at the top); in such a
  flat tree the nearest item before one, a level up, is its parent. Tree
  items nested in tree items are related by where they sit.

| Platform | Labels | Controls | Groups and tree items |
| --- | --- | --- | --- |
| Linux (AT-SPI) | `labelled-by` / `label-for` | `controller-for` / `controlled-by` | `member-of`; `node-child-of` / `node-parent-of`, and a tree item's `level` attribute |
| Windows (UIA) | (the field's name is its caption) | `ControllerFor` | a tree item's `Level` |
| macOS | `AXTitleUIElement` / `AXServesAsTitleForUIElements` | `AXLinkedUIElements` | an outline row's `AXDisclosureLevel`, `AXDisclosedByRow`, `AXDisclosedRows` |
| Web | (the field's name is its caption) | `aria-controls` | a tree item's `aria-level` |

Ids are matched within a window's tree. Nothing is inferred beyond the
above: a label beside a field without them isn't related to it.

### Positions in a set

An item (a list item, tree item, tab, radio button or menu item) says where
it is in its set, the "3 of 12" a screen reader reads.
`platform::access::position` works it out once for every bridge
(`A11yNode::set_position`): what its widget declares
(`Element::a11y_position(index, count)`, `AccessNode::position`), else
counted from the tree: a radio button in its group (as member-of), a flat
tree's item among the items of its level between its parent item and the
next item a level up, any other item among the items of its role under the
nearest list, tree (or tree item), tab list or menu, through the groups
between. A virtualized list builds only the rows in view, so
`virtual_list` declares each row's place among all of them, and `tree`
each row's among its parent's children (the rows not built counted too).

| Platform | An item's place |
| --- | --- |
| Linux (AT-SPI) | the `posinset` and `setsize` object attributes (as GTK and Chromium give them), beside a tree item's `level` |
| Windows (UIA) | `PositionInSet` and `SizeOfSet` (Windows 10 1703 properties; UIA's own count of same-typed siblings would miss the rows not built) |
| Android | a list's `CollectionInfo` (its items, one column) and each list item's `CollectionItemInfo` (its row) |
| Web | `aria-posinset` and `aria-setsize` |
| macOS | not exposed: AppKit has no such attribute outside WebKit (VoiceOver counts an `AXList`'s or `AXOutline`'s rows itself); a tree item's level is its `AXDisclosureLevel` |
| iOS | not exposed: UIAccessibility has no such property (VoiceOver reads a data table's row and column, not a list item's place) |

App tests (`src/a11y_relations_tests.rs`, `src/widgets/virtual_list_tests.rs`)
check a tree's items, a radio group, a tab bar and a virtualized list's row
5000 of 10000; unit tests cover the counting and the AT-SPI, UIA and ARIA
encodings. CI requires all four position checks.

- The X11 AT-SPI client found "PNG" first of three format chips and
  "Music" second of three folders in the media browser.
- `uiademo --positions` read `PositionInSet` and `SizeOfSet` through the
  providers' COM interfaces. The managed UIA client can't name them.
- The web self-test read "Add ten" as 1 of 1 in the open menu.
- The Android probe saw a 3×1 collection with "Note 2" at row index 1.

### Scroll bars

Each scroll bar is a node too, after its container's content (so the
content keeps its places): `Role::ScrollBar`, at the bar's strip (where a
classic bar is, while an overlay one is hidden), with
`AccessNode::scroll_bar`, an `AccessScroll` for the way it goes: its
orientation (`horizontal`) and its value (`offset`, from 0 to `max`). A
container scrolling both ways ([`scroll_both`](widgets.md#scrolling-both-ways-and-grids),
`text_view`) has two, its vertical and its horizontal one. Setting a bar's
value scrolls its container there, by the same wheel as the other scroll
actions.

| Platform | What a scroll bar is |
| --- | --- |
| Windows | a `ScrollBar` control with its `Orientation` and the `RangeValue` pattern (`Value` the offset, `Minimum` 0, `Maximum` the largest offset, `LargeChange` a page, `SmallChange` a line; `SetValue` scrolls, a value outside the range is refused; a `RangeValue.Value` property change as it moves); its container is the pane with the Scroll pattern (above) |
| macOS | the scroll area's `AXScrollBar`s (above; settable), its `accessibilityVerticalScrollBar` and `…HorizontalScrollBar`, with `AXOrientation` and `AXValue` |
| iOS | left out: UIKit has no scroll bar elements |
| Android | a node with its `RangeInfo` (a float range, 0 to the largest offset, at the offset) and its state description (the percentage, API 30), set with `ACTION_SET_PROGRESS` and stepped a page with `ACTION_SCROLL_FORWARD` / `BACKWARD`, each offered only the ways it can go; as it moves it says so as a `SeekBar` does, `TYPE_WINDOW_CONTENT_CHANGED` with `CONTENT_CHANGE_TYPE_STATE_DESCRIPTION` (API 30), `TYPE_VIEW_SELECTED` before |
| Linux | a scroll bar (`ROLE_SCROLL_BAR`) with the `HORIZONTAL` or `VERTICAL` state and `Value` (settable) |
| Web | an ARIA `scrollbar` with `aria-orientation`, `aria-valuenow`, `aria-valuemin`, `aria-valuemax`, and `aria-controls` naming its container |

Unit-tested: the AT-SPI role, states and `Value` (set too), the ARIA
overlay's data, UIA's numbers for a bar, where its `SetValue` goes (a value
outside the range refused) and the `RangeValue.Value` change a scroll
plans; App tests of the tree's bars and of setting one through the platform
mirror (`src/scroll_bar_more_tests.rs`), and of touchdemo's view under
Windows', classic, overlay and touch bars: `SetValue`'s events to the
maximum and to the middle scroll the list there, its rows move by as much,
and the swaps raise the bar's Value and the list's Scroll percent
(`src/uia_events_tests.rs`). In CI:

- X11: the probe set the bar to its maximum and saw the list reach the end.
- macOS: `axprobe` set the vertical bar's `AXValue` to 0.5 and read it back.
- Windows: the UIA walk finds both `ScrollBar` controls in `touchdemo`
  (required). The range actions are required too: `uiademo --scroll-bars` drives the bars' RangeValue through
  their COM interfaces in-process, and `uia-patterns.ps1 -ScrollBars` sets
  `touchdemo`'s vertical bar to its maximum and to the middle through the
  .NET client; each time the app must scroll the list there, `Value` read
  it back, the list's `VerticalScrollPercent` follow, "Row 29" move on
  screen by as much and a `RangeValue.Value` change come, and a value past
  the end must be refused; then the strip of chips' horizontal bar the
  same way (the strip's offset, its `HorizontalScrollPercent`, "Chip 11"
  moving left by the whole range and back by half). `uia-patterns.ps1
  -Table` drives `tabledemo`'s table, which scrolls both ways: its
  DataGrid's Scroll pattern is horizontally and vertically scrollable,
  `SetScrollPercent(100, NoScroll)` takes its columns to the end (the last
  header comes in, the frozen `#` stays put, the rows stay, the
  `HorizontalScrollPercent` change comes), `Scroll(LargeDecrement,
  NoAmount)` pages back, and its sideways bar's `SetValue` to the maximum
  and the middle moves the columns there. `uiademo --patterns` drives a
  both-ways pane's Scroll pattern through its COM interface. Each passed on
  a windows-latest probe run before it was required, as did the wheel and
  keys script's check that the table's `HorizontalScrollPercent` goes from
  0 to 100 under a sideways wheel.
- Android (API 34, required): `.github/a11y/android/test-scrollbar.sh`
  has the probe's `Menu` service set androiddemo's list bar to its start,
  its end and its middle with `ACTION_SET_PROGRESS`, then step it a page
  back and forward; each time the app's offset, the bar's `RangeInfo` and
  "Row 0"'s place on screen must agree, and the bar offer scroll forward
  and backward only the ways it can go. Each move must be announced: the
  list's `TYPE_VIEW_SCROLLED` with its scroll y (its largest at the end,
  half of it in the middle) and its delta, the bar's state description
  change with its new value ("100%", "50%"). Then the strip of chips'
  sideways bar the same way ("Chip 1" moving, the strip's scroll x), its
  directional actions (scroll right at its start, left at its end) and a
  scroll right and left on it. It passed on a local API 34 emulator in
  every run, and on an API 34 probe run (x86_64), before the sideways part
  was made part of the required step; on API 26 the bar's moves come as
  `TYPE_VIEW_SELECTED` and the rest passes the same.

## Toasts

A toast is an `Alert` node. When one appears (a name the tree before didn't
have), each platform announces it: UIA's notification event (Windows),
`AXAnnouncementRequested` (macOS), `UIAccessibilityAnnouncementNotification`
(iOS), `TYPE_ANNOUNCEMENT` (Android), `object:announcement` from the
notification node, which is also a polite live region (`live`,
`container-live` attributes), on Linux, and an ARIA `alert` on the web.
`touchdemo` on a desktop raises one, "Row 2 tapped", when "Row 2" is tapped,
for the out-of-process checks below.

**Subtitles** reach screen readers the same way. A `video_view` showing
subtitles (`stipple::video`, see [video.md](video.md#subtitles)) holds an
`Alert` node over the video named by the cues showing, a line each, and no
such node while none is: each new cue is a name the tree didn't have, which
each platform announces as above (a polite live region on Linux, an ARIA
`alert` on the web). The cues are drawn as frames come, without a rebuild;
when the view's paint draws cues other than those the tree was built with,
it asks the app for one rebuild, which brings the tree up to date.

## Range values, tables and captions

**Range values.** A slider, a progress bar and a number input carry their
value along a range (`AccessNode::range`, an `AccessRange`: value, minimum,
maximum, step, and whether a slider's track runs right to left);
`widgets::slider`, `progress_bar` (now `Role::ProgressBar`) and
`number_input` declare theirs, and any element can with
`Element::a11y_range(AccessRange::between(min, max).value(v).step(s))`. A screen reader reads it, and sets a slider's or a
number input's (a progress bar's is read-only). Setting goes through the
same events on every platform (`platform::access`): a slider is pressed just
inside its box at the value's place and the pointer moved to the exact
place (what its drag handler reads; mirrored on a right-to-left track), a
number input gets the number typed and Enter. An increment is a step (the
range's step, else a twentieth of it).

| Platform | What a range is | How a screen reader sets it |
| --- | --- | --- |
| Windows | the RangeValue pattern (Value, Minimum, Maximum, SmallChange, LargeChange, IsReadOnly) | `SetValue` |
| macOS | `AXValue` (a number) with `AXMinValue`, `AXMaxValue`, `AXValueDescription` ("50%") | setting `AXValue`, `AXIncrement` / `AXDecrement` |
| iOS | the element's value as words ("50%"); a slider is adjustable | `accessibilityIncrement` / `…Decrement` (swipe up and down) |
| Android | `RangeInfo` (as floats) | `ACTION_SET_PROGRESS`, `ACTION_SCROLL_FORWARD` / `BACKWARD` (a step, as on a `SeekBar`) |
| Linux | `Value` (current, minimum, maximum, increment, text) | setting `Value.CurrentValue` |
| Web | `aria-valuenow`, `aria-valuemin`, `aria-valuemax`, `aria-valuetext` | not settable (read-only) |

A moved value raises UIA's RangeValue.Value property change,
`AXValueChanged`, `TYPE_VIEW_SELECTED` (as a `SeekBar` does) and
`object:property-change:accessible-value`.

**Tables.** A table's node says how many rows and columns it has
(`AccessNode::table`), all of them: a virtualized `widgets::table` builds
only the rows in view, so it declares its size (`Element::a11y_table`, its
header row counted as row 0) and each built row its index
(`Element::a11y_row`); scrolled sideways it builds only the columns in view
too, so each built cell and column header declares its column
(`Element::a11y_column`). Every row and cell (and column header) gets its place
(`AccessNode::cell`): a row's index is the one it declares, else the one after
the row before; a cell's column is the one it declares, else the one after
the cell before, through the groups that wrap them (a row's plain groups are
left out of the tree: its cells are its children). A table built by hand from `Role::Table`,
`Role::Row` and `Role::Cell` is counted as it is. `AccessTable::frozen` says
how many leading columns stay put while the others scroll sideways.

| Platform | The table | A cell |
| --- | --- | --- |
| Windows | Grid (`RowCount`, `ColumnCount`, `GetItem`) and Table (column headers, row major) | GridItem (row, column, spans of 1, its grid) and TableItem (its column's header) |
| macOS | `AXRowCount`, `AXColumnCount`, `AXRows`, `AXColumnHeaderUIElements` | `AXRowIndexRange`, `AXColumnIndexRange`; a row's `AXIndex` |
| Android | `CollectionInfo` | `CollectionItemInfo` (a header is a heading) |
| Linux | `Table` (size, `GetAccessibleAt`, index math, column headers, selected rows) | `TableCell` (position, spans, its table, its column's header) |
| Web | `aria-rowcount`, `aria-colcount` | `aria-rowindex`, `aria-colindex` |
| iOS | a data table (`UIAccessibilityContainerDataTable`: `accessibilityRowCount`, `accessibilityColumnCount`, `accessibilityDataTableCellElementForRow:column:`, `accessibilityHeaderElementsForColumn:`) holding its cells' elements | `accessibilityRowRange`, `accessibilityColumnRange` (`UIAccessibilityContainerDataTableCell`); a header has the header trait |

A cell in a row (or a column) the table hasn't built isn't there to give: UIA's `GetItem`
fails, AT-SPI's `GetAccessibleAt` returns a null reference, iOS's cell
lookup returns nil.

**Captions.** A control names its caption with `Element::labelled_by(id)`
and the caption `Element::a11y_id(id)`. A plain unnamed group labelled so
(a widget's wrapper, as a number input's field and steppers) hands it to the
first control inside it. Every bridge takes it from the one labelled-by
relation `platform::access::relations` works out (see
[Relations](#relations)): Linux: `labelled-by` / `label-for`; Windows: the
`LabeledBy` property (and a field whose name is its text is named by its
caption); Android: `setLabeledBy`; web: `aria-labelledby` (by the caption's
id); macOS: `AXTitleUIElement`; iOS: the control's label (a field's, or
an unnamed control's, is the caption; a named one's starts with it unless
its name already says it).

**Text attributes.** A node with text says how it is drawn
(`AccessNode::font`: family, size, weight, italic; the family is the app's
font's when the text names none). A field's text changing and its caret
or selection moving raise UIA's `TextChanged` and `TextSelectionChanged`
events (AT-SPI had its text and caret events already).

### Text attribute runs

Rich text varies within one node: a bold word, a
link, a phrase in another language, a highlighted search match.
`AccessNode::text_runs()` returns its `AccessTextRun`s, in order and
covering the node's name with no gaps. Each run has a byte range, a font
(family, size, weight, italic), underline, strikethrough, foreground and
background colors, a link target and a language. The runs come from the
rich text's spans:

- `Element::rich_text` and `label` / `paragraph` with a `RichText`. An
  inline image reads as its alternative text, as the name does, and the
  runs after it shift to match.
- The `rich_editor`'s marks and links.
- A `text_view`'s highlighted matches and selection, across the lines on
  screen.

`SpanStyle::link(url)` and `SpanStyle::language(tag)` say what a span
means without changing how it's drawn.

Text drawn all alike has one run. A control named by its `a11y_label` has
no runs of its text. Text cut short with an ellipsis reads as one run,
because its name is the whole text.

The runs are built only when a bridge asks for them. The tree keeps a
shared handle on the laid-out spans and does no work per frame. Trees
still compare by the runs' content, so an unchanged frame is skipped.

How each platform reports the runs:

- **Windows (UIA).** `ITextRangeProvider::GetAttributeValue` returns the
  run's value, or `UIA_MixedAttributeValue` over a range whose runs
  differ. The attributes are `FontName`, `FontSize`, `FontWeight`,
  `IsItalic`, `IsReadOnly`, `UnderlineStyle`, `StrikethroughStyle`,
  `ForegroundColor`, `BackgroundColor` and `Culture` (its LCID).
  `FindAttribute` goes over the runs forward and backward, and the
  `Format` unit expands and moves by run.
- **Linux (AT-SPI).** `Text.GetAttributeRun`, `GetAttributes`,
  `GetAttributeValue`, `GetDefaultAttributes` and `GetDefaultAttributeSet`
  use the GTK/ATK names: `family-name`, `size` in points, `weight`,
  `style`, `underline`, `strikethrough`, `fg-color` / `bg-color` (16-bit
  "r,g,b") and `language`.
- **macOS.** `AXAttributedStringForRange` returns an attributed string per
  run with `AXFont` (name, family and size; the weight and slant are in
  the face's name), `AXForegroundColor`, `AXBackgroundColor`,
  `AXUnderline`, `AXStrikethrough`, `AXLink` (an `NSURL`) and
  `AXLanguage`.
- **iOS.** `accessibilityAttributedLabel` / `accessibilityAttributedValue`
  mark `UIAccessibilitySpeechAttributeLanguage` over runs in another
  language.
- **Android.** The node's text is a `SpannableString` carrying
  `StyleSpan`, `UnderlineSpan`, `StrikethroughSpan`, `ForegroundColorSpan`
  / `BackgroundColorSpan`, `URLSpan`, `LocaleSpan` and `AbsoluteSizeSpan`.
  Text drawn all alike stays a plain string.
- **Web.** The ARIA overlay renders rich static text as markup:
  `<strong>`, `<em>`, `<u>`, `<del>`, `<mark>`, `<a href>` (a click on it
  clicks the app, and the page doesn't navigate) and `lang`.

Not covered:

- UIA's `Link` attribute (its value is a range inside the document, not a
  URL).
- AT-SPI's `Hypertext` / `Hyperlink` (a link reads as underlined and
  colored, but without its URI).
- Spelling errors (`invalid:spelling`): there is no spell checker.
- Plain text's own decoration (`Element::decorate`) and color in its
  single run.

App tests (`src/a11y_runs_tests.rs`) read the runs of a rich line, a rich
editor and a text view, and check them through the platform's tree. Each
bridge's logic has unit tests.

`touchdemo` with `TOUCHDEMO_RANGES` shows the line "Rich bold link
bonjour", and these out-of-process checks read its attributes:

- `atspi-walk.py`, which passes locally under Xvfb.
- `uia-ranges.ps1`, with `uiademo --patterns` in-process.
- `axprobe --ranges`.

`androiddemo`'s caption "Type your name:" and `webdemo`'s "Notes" caption
are rich, for the Android probe and the web selftest. CI requires the text
run checks on all five platforms.

App tests (`src/a11y_range_tests.rs`) set a slider (both directions,
exactly to its end, a step down) and a number input through those events,
check a progress bar refuses, number a virtualized table's rows as it
scrolls and a hand-built one's, and follow a caption. `touchdemo` with
`TOUCHDEMO_RANGES` set shows a "Volume" slider, a captioned "Level" number
input, a progress bar and a 20-row table (under the light theme, so they are
Stipple's own and not live OS controls) for the out-of-process checks:
`atspi-walk.py` with `ATSPI_WALK_RANGES=1` (passing locally under Xvfb),
`uia-ranges.ps1` (Windows), `axprobe --ranges` (macOS); `androiddemo` has a
"Volume" slider the Android probe reads and sets. Each is a required CI
step.

## Characters

Where a platform's API speaks of a character as something to read or move
by, it gets what the caret steps by: a grapheme cluster (an emoji sequence,
a letter with its combining marks, `\r\n`; see
[fonts.md](fonts.md#one-character-to-the-caret)). Offsets stay in the unit
each API defines.

| Platform | Offsets | A character |
|---|---|---|
| Linux (AT-SPI) | code points, as the protocol counts (`CharacterCount`, `CaretOffset`, `GetText`); `GetCharacterAtOffset` answers the one code point at the offset | `GetTextAtOffset` / `BeforeOffset` / `AfterOffset` with `TEXT_BOUNDARY_CHAR` and `GetStringAtOffset` with `CHAR` granularity return the whole cluster around the offset, with its start and end, as GTK does; words, sentences and lines end at cluster edges (a word keeps its last letter's accent) |
| Windows (UIA) | none shown to clients (ranges; their text is UTF-16) | `TextUnit_Character`: `ExpandToEnclosingUnit`, `Move` and `MoveEndpointByUnit` go by cluster; no word, line or format unit starts inside one |
| macOS | UTF-16 (`AXSelectedTextRange`, `AXNumberOfCharacters`, ranges for attributed strings) | VoiceOver finds characters in `AXValue` itself; the caret and selection it reads are at cluster edges |
| iOS, Android, web | the text is given whole (a value, a node's text, an ARIA name) | the screen reader's own; nothing is asked of the app by character |

A caret or selection an assistive technology sets (`SetCaretOffset`,
`SetSelection`, a UIA range's `Select`, `AXSelectedTextRange`) lands on
cluster edges: an offset inside a cluster is the cluster's start, which is
what the next report then says.

The probes use `a👩‍🚒éz`, with a joiner in the firefighter and a combining
acute accent after the `e`. In the [Windows UIA run](https://github.com/KarpelesLab/stipple/actions/runs/50691120329/job/156418394941),
two `Character` moves from the initial `a` returned the whole firefighter
and then the accented letter. On Linux the AT-SPI client got those same
clusters by asking at the joiner and the accent. A selection from offsets
2 to 5 came back as 1 to 4, covering just the firefighter.

In a local X11 run with Orca 48.1, moving left through the field in
`touchdemo` logged `é` and `👩‍🚒` as separate, complete utterances in
Orca's `SPEECH OUTPUT`. This checks the text Orca sends to the synthesizer.

## Keyboard focus

Text fields, and other elements with a key handler, take keyboard focus.
So do buttons and the other controls a tap activates: an element with
`on_tap` whose role is a button (the role a tap handler implies), checkbox,
radio button, switch, tab, select, list or tree item, table row, cell or column header. Menu items don't: an open menu takes the
arrow keys, Enter and Escape itself. Neither does a control inside another
focusable element (a password field's reveal button is part of the field,
a list's rows are part of a list that takes focus as a whole).

- Tab moves focus to the next of these in the tree's order, Shift+Tab to
  the previous one, wrapping round. While a modal overlay (a dialog, a
  message box) is up, Tab stays in it.
- Enter or Space presses the focused button: its `on_tap` handler runs, as
  for a tap at its middle. Other keys don't reach it, except the arrows,
  Home and End inside an element made a `focus_group` (a group of chips or
  radio buttons): they move focus to the previous, next, first or last
  control in it, wrapping, with Left and Right swapped in a right-to-left
  layout. In a `FocusGroup::Select` group (radio buttons, `choice_chips`) the
  control focus lands on is pressed too, and Tab stops at one control of the
  group only: the checked one, else the first.
- The focus ring goes round it, a little outside its edge (so it shows on a
  button filled with the ring's color). Where a clip around the button
  would cut a ring standing there (a button flush with a scroll list's edge,
  a `swipe_row`'s content, the window's edge), the ring is drawn inside its
  edge instead, so it always shows (see
  [pointer events](pointer-events.md)).
- The accessibility tree says it is focused, so each platform announces the
  move as it does for a field: UIA's focus-changed event (Windows),
  `AXFocusedUIElementChanged` (macOS), `object:state-changed:focused` and
  `focus:` (AT-SPI), `TYPE_VIEW_FOCUSED` (Android).
- **Focus follows its element from one frame to the next**, by the
  element's [identity](#identity), not by the order handlers were
  registered in: keyed rows inserted above the focused one, or reordered
  around it, leave it focused (Enter presses it, Tab goes on from it, a
  field goes on taking the typing and keeps an input method's composition).
  A focused element that goes, or stops taking focus, takes the focus with
  it: nothing is focused until Tab or a click gives it to something, and
  no node of the accessibility tree is focused, rather than the neighbour
  now in its place. An unkeyed element is its place below its nearest keyed
  ancestor (see [Element identity](animation.md#element-identity)): a
  change outside that ancestor leaves it alone, and rows inserted before
  it among its unkeyed siblings leave the focus with the place. With no
  key at all on it or above it, the focus also goes by the order fields
  were registered in, as before identities, where the place finds no field
  or something before it moved the place: an error label appearing above
  an unkeyed form leaves the focus, and the composition, in the field being
  typed in, its fields in a column of their own or right under the label.
- A click or a tap doesn't focus a button, as AppKit's buttons and the web's
  `:focus-visible` behave: a pointer user never sees a ring left on the
  button they clicked. A click on a button takes the focus away from a field,
  as before; a click on a field focuses it.
- **The ring shows for the keyboard** (`:focus-visible`): after Tab, the
  arrow keys, Home, End, Enter or Space, or a gamepad. A click or a tap on
  something that takes the focus (a navigation bar, a list) moves it there
  without a ring, until a key is used; a text field shows its ring however
  it got the focus, as the web does. A game menu's spatial group taking the
  focus by itself shows it unless a tap came last. The ring is drawn with
  the layer its element is in, so a sheet, a dialog's scrim or a popup over
  the element covers it.

### Moving focus from the app

- `.autofocus()` on an element focuses it the first time it's laid out
  (or the first focusable inside it): the search field of a popup that
  opens, the name field of a dialog, the field of a window that opens. It
  doesn't take focus again while it stays; when it goes away with focus in
  it, focus goes back to where it was before.
- `cx.focus(key)` in a view, and `handle.focus(window, key)` from a handler
  or another thread, focus the element keyed `key` (`Element::key`), or the
  first focusable inside it, once the window's next build is laid out, so an
  element the same handler made appear can take it. A find bar that closes
  gives focus back to the terminal with
  `handle.focus(cx.window_id(), "terminal")`. `cx.blur()` and
  `handle.blur(window)` take focus away.
- While a modal overlay is up, focus only moves into it (or the overlays
  above it), as Tab does.

`App::focus_next` and `App::focus_prev` move it from tests. The App tests in
`src/tab_focus_tests.rs` tab across a field, two buttons and a checkbox
both ways, press with Enter and Space, check the ring's pixels, that a click
leaves no focus on a button and that a modal dialog keeps Tab inside it;
`src/focus_tests.rs` checks autofocus, focus by key and a dialog's Enter and
Escape; `src/focus_identity_tests.rs` checks that focus stays on a keyed
button or field when rows come in above it or reorder around it, typing and
an input method's composition included, that a focused keyed row that goes
leaves nothing focused, what an unkeyed row's place gives, that an error
label above an unkeyed form leaves the focus and the composition in the
field and a field coming into a toolbar beside the form leaves it there by
its place, and that a button held down and an open context menu stay their
row's.

## Windows

The window answers `WM_GETOBJECT` with the root of a tree of hand-built UI
Automation providers (`stipple::platform::uia`, COM vtables written by hand).
The root is hosted by the window's own provider (`UiaHostProviderFromHwnd`),
so it sits in the desktop's tree under the window. Each node answers its
control type, name, bounds in screen pixels (logical bounds scaled by the
window's DPI and offset by the client area's position, worked out when
asked), keyboard focusability and focus; navigation goes to the parent,
siblings and children; the root finds the focused node and the deepest node
under a point. Buttons, menu items, checkboxes, radio buttons, switches,
selects, tabs and column headers have the Invoke pattern, which clicks the middle of the node.
The tree is rebuilt only when it changes, and a replaced tree is kept while a
client still holds any of its elements. When focus moves to another node
(Tab), the window raises UIA's focus-changed event
(`UiaRaiseAutomationEvent`, `UIA_AutomationFocusChangedEventId`) for it, if
a client listens: screen readers follow focus through that event, and
without it only learn of a Tab when they ask again. The root, which has no
name of its own, leaves its name to the window's provider, so it reads as
the window's title ("Stipple Touch window").

Besides Invoke, each provider has the control patterns its node calls for,
each an interface with a vtable of its own (`platform/uia/patterns.rs`,
`uia/text.rs`; which node gets what, its name and value, the text units,
the scroll math and the events a swap plans are worked out without COM in
`platform::uia_logic`):

- **RangeValue** on sliders, progress bars and spin buttons, **Grid** and
  **Table** on tables, **GridItem** and **TableItem** on their cells and
  column headers (`platform/uia/grid.rs`; see
  [above](#range-values-tables-and-captions)), and the `LabeledBy` property.
- **Value** on text fields and spin buttons. A field whose text the tree
  carries is named by the caption it is `labelled_by` (or nothing) and
  valued by its text, so a screen reader doesn't read it twice; `SetValue`
  focuses it and types the new text through the input-method path.
- **Toggle** on checkboxes and switches (a click), which have their own
  control types now, as selects, spin buttons, toolbars and separators do.
- **Selection** on lists, trees, tables and tab bars, and **SelectionItem**
  on their items and on radio buttons (select is a click).
- **ExpandCollapse** on what expands and on selects (a tree item opens with
  a click and the arrow key its tree takes).
- **Relations** (`uia/relations.rs`): `ControllerFor` names the elements a
  node controls (a select's open list, a tab's panel), a tree item has its
  `Level` (see [Relations](#relations)) and an item its `PositionInSet` /
  `SizeOfSet` (see [Positions in a set](#positions-in-a-set)). Invoke, Toggle, SelectionItem and
  ExpandCollapse on a node scrolled out of view scroll it into view before
  their click (`uiademo --relations` checks the properties and a scrolled
  Invoke in-process, in a required step).
- **Scroll** on scroll containers (a plain `Element::scrollable` is a Pane):
  the percentages and view sizes, `Scroll` a page or a line, and
  `SetScrollPercent`; **ScrollItem** on what they hold (`ScrollIntoView`).
- **Text** on fields, spin buttons and labels: the document range, the
  selection (or an empty range at the caret), and ranges that read their
  text, select it in the field, expand to and move by characters, words,
  lines and the whole text, compare their endpoints, find text and report
  their boxes (the node's box shared evenly between its characters). A
  character (`TextUnit_Character`) is a grapheme cluster (see
  [Characters](#characters)). A
  range is a COM object of its own, freed on its last release, holding a
  reference on its element. Its text attributes are its runs' (see [Text
  attribute runs](#range-values-tables-and-captions)): the run's value or
  the mixed value, `FindAttribute` by run, the `Format` unit.

A tree swap raises, besides the focus change, property-changed events
(Name, Value, ToggleState, ExpandCollapseState, SelectionItemIsSelected,
the scroll percentages, RangeValue.Value), `TextChanged` and
`TextSelectionChanged` on what has the Text pattern, structure changes
where children came or went (`ChildrenInvalidated` on their container, a
`ChildAdded` raised by each child that came in, and a `ChildRemoved` on the
container naming each that went by its runtime id; more than three at once
are one `ChildrenBulkAdded` or `ChildrenBulkRemoved` on the container),
`ElementSelected` for a newly selected item, and
`UiaRaiseNotificationEvent` for each toast that appeared (looked up at run
time: Windows 10 1709 and later), which Narrator and NVDA read out. Pattern
actions reach the window as events queued for it (`queue_a11y_events`),
delivered once UIA's call returns.

**CI** (`visual-windows`, *Read and drive a running window through UI
Automation*): `.github/scripts/uia-walk.ps1` starts `touchdemo` and, from
PowerShell's process, uses the .NET UI Automation client (the cross-process
path Narrator, NVDA and JAWS use):

- gets the "Stipple Touch" window from its handle (`AutomationElement.FromHandle`
  on the process's main window, so no other top-level window is asked
  anything), and walks every
  element under it with the control-view walker, printing each one's control
  type, name, bounds, focusability and patterns;
- finds a `Button` "Row 0", an `Edit` (the text field) and a `Text`
  "Rows tapped: N";
- checks the button's bounds are inside the window's on screen, and that
  `AutomationElement.FromPoint` at its middle returns it;
- invokes the button through its Invoke pattern: the app logs the tap and the
  tree, read again, says "Rows tapped: N+1";
- presses Tab and reads `AutomationElement.FocusedElement`, which must be a
  control in the window with keyboard focus (when the window got the
  foreground).

`uiademo` still checks the providers through their vtables in-process, and
with `--patterns` drives every pattern through the interface
`GetPatternProvider` hands out (RangeValue on a slider and a progress bar,
Grid, Table, GridItem and TableItem on a table, `LabeledBy`, and the text
attributes too); `--scroll-bars` does the same for scroll bars (see
[Scroll bars](#scroll-bars)).

`.github/scripts/uia-roles.ps1` also found the panes and scroll bars in
`touchdemo` and checked the media browser's folder tree, "Music" item,
"Files" grid, "Name" header, "Play" button and position slider in CI.

A further step, *UI Automation patterns and events*,
runs `uiademo --patterns`, then `.github/scripts/uia-patterns.ps1` against
`touchdemo`: the field's Value is read and set (the app logs the text) and
its Text read (the document range, the selection); "Remember" is toggled
(the app logs it, the state reads back, a property-changed event comes);
the list's Pane goes to 100% with `SetScrollPercent` (logged) and ScrollItem
brings "Row 0" back; the strip pages with `Scroll`; and invoking "Row 2"
raises a toast, which must appear in the tree with a structure-changed
event (the check logs which kinds came). The toast's layer comes in beside
the window's content, which goes a level down under a new node; the
window's live controls keep their ids, so no child window comes or goes,
and the event is the provider's own: the `ChildAdded`s of the layer and of
the content's new node, raised from inside the window (a structure change
raised by the root alone, the window's own element, wasn't seen reaching
the client). .NET's client has no API for UIA's notification event, so that one
is left to NVDA. It passes on the runner and is required. A step of its own
runs the script again with `-ScrollBars` for the scroll bars' range actions
(required, see [Scroll bars](#scroll-bars)).

**NVDA** (`screen-reader-windows`): `.github/scripts/nvda-windows.ps1`
downloads a pinned NVDA release from nvaccess.org (checked against its
SHA-256), makes a portable copy with the launcher's
`--create-portable-silent` (or unpacks the launcher with 7-Zip if that
fails), and starts it with `-m` (no dialogs, sounds or start message), its
log at debug level, and a fresh configuration: no welcome, update or usage
dialogs, the laptop keyboard layout, Insert as the NVDA key, and a synth that
makes no sound (`.github/a11y/windows/stippleSpy.py`, loaded from the
configuration's scratchpad; NVDA's own "silence" synth never reports its
speech done, which stops say all). NVDA logs everything it says as
`Speaking [...]`, so the script reads its log while it types NVDA's
commands (`keybd_event`, which NVDA's keyboard hook takes as typed keys):

- the script brings "Stipple Touch" to the front and records whether
  NVDA names the window before focus moves inside it.
- Tab: the app focuses its field, raises the focus event, and NVDA says
  "edit"; NVDA+Tab (report the focus) says it again;
- NVDA+B (read the foreground window): NVDA reads the controls through UIA,
  "Row 0" with its role "button" and "Rows tapped: 0";
- NVDA+Shift+Right (next object) from the field, until NVDA's navigator says
  "Row 0" "button";
- NVDA+Enter (activate the navigator object): NVDA invokes the button
  through UIA, the app logs the tap, and NVDA+B then reads "Rows tapped: 1";
- the keyboard alone: Tab until NVDA announces "Row 0" (the app focuses the
  button and raises the focus event), which it must call a button; Space and
  then Enter press it (the app logs both taps); Shift+Tab goes back to the
  field ("edit");
- the script also records whether NVDA announces "Row 1" under the mouse
  and whether it speaks the "Row 2 tapped" toast after a UIA invocation.
  In the master run it spoke the toast and stayed silent over "Row 1".

The required job passed in CI, including Tab to the button, Space, Enter
and Shift+Tab back to the field. NVDA named the window when focus first
moved inside. The window name, mouse and toast checks are optional.
The job uploads NVDA's whole log.

A further step, *UI Automation range values, tables and text attributes*
(`.github/scripts/uia-ranges.ps1`, on `touchdemo` with `TOUCHDEMO_RANGES`),
reads and sets the slider's RangeValue (the app logs the new volume, a
property-changed event comes), reads the progress bar's (read-only), sets
the spin button's and follows its `LabeledBy` to "Level", reads the table's
Grid and Table patterns and a cell's GridItem and TableItem, a label's
`FontName`, `FontSize` and `FontWeight`, and waits for the field's
`TextChanged` and `TextSelectionChanged` events. It passes on the runner
and is required (and `uiademo --patterns`, required, drives the new
patterns in-process).

Not covered: alignment and the other paragraph attributes, glyph-accurate
character boxes, `RangeFromChild`; no Window pattern; Grid and Table on
tables only (not trees or lists); `CanSelectMultiple` is always false; a
reorder is a `ChildrenInvalidated`, not `ChildrenReordered`. The patterns and events
are build- and clippy-checked for Windows and their logic unit-tested on
every host, and run on the Windows runner in CI (required). Narrator and JAWS aren't tried.

## macOS

The view is an accessible `AXGroup` whose `accessibilityChildren` are
`NSAccessibilityElement`s built from the tree, each with its role
(`AXButton`, `AXTextField`, `AXStaticText`...), label and frame in screen
coordinates (the node's bounds converted through the view's window). The
focused node's element is `AXFocused`, the view answers
`accessibilityFocusedUIElement` with it (what an assistive app reads as the
application's `AXFocusedUIElement`), and when focus moves to another node
the window posts `AXFocusedUIElementChanged` on its element, which VoiceOver
follows.

The elements are run-time subclasses of `NSAccessibilityElement` that
remember their node's identity (`macos/ax_value.rs`; what they say is worked
out by the AppKit-free `macos/ax_plan.rs`), and are kept from one tree to the
next by it: a node's element is the same object while the node lives:

- **Values.** A text field whose name is its text has that text as its
  `AXValue`, with `AXNumberOfCharacters`, `AXSelectedTextRange` /
  `AXSelectedText` (UTF-16 units), `AXInsertionPointLineNumber` (0: one
  line) and `AXVisibleCharacterRange`; its label is then its caption
  (`labelled_by`), or none, so VoiceOver doesn't read the text twice. A
  password field is an `AXTextField` with the `AXSecureTextField` subrole
  and no value. Checkboxes are `AXCheckBox` (a switch with the `AXSwitch`
  subrole), combo boxes `AXPopUpButton`; checkboxes, switches, radio buttons
  and tabs have an `AXValue` of 0 or 1.
- **Setting.** An assistive app can set a field's `AXValue` (the field's
  text is replaced through the input-method path, after a click to focus it)
  and its `AXSelectedTextRange` (the field selects it); nothing else is
  settable (`isAccessibilitySelectorAllowed:`).
- **Ranges and tables.** A slider or a progress bar has its number as its
  `AXValue`, with `AXMinValue`, `AXMaxValue` and `AXValueDescription`; a
  slider's element (`StippleAXRangeElement`, `macos/ax_range.rs`) takes a
  new `AXValue` and `AXIncrement` / `AXDecrement`. A table has
  `AXRowCount`, `AXColumnCount`, `AXRows` and `AXColumnHeaderUIElements`, a
  row its `AXIndex`, a cell its `AXRowIndexRange` and `AXColumnIndexRange`.
- **Scrolling.** A plain scroll container is an `AXScrollArea` (a list, tree
  or table keeps its role) with an `AXScrollBar` after its content, also
  its vertical or horizontal scroll bar: the bar's `AXValue` (0 to 1) is how
  far it is scrolled and can be set, and `AXIncrement` / `AXDecrement` page
  through it. There's no `AXScrollToVisible`: the protocol has no method
  for it, and overriding the legacy `accessibilityActionNames` to add one
  left every element with no actions as AppKit reported them (`AXPress`
  included; seen in CI), so it was taken out.
- **Links and static text** (`macos/ax_links.rs`, set once a window's
  elements are made): a control `labelled_by` a caption has the caption's
  element as its `AXTitleUIElement` (and the caption it among its
  `AXServesAsTitleForUIElements`), a control has what it controls among its
  `AXLinkedUIElements`, a tree item its `AXDisclosureLevel` (0 at the top),
  `AXDisclosedByRow` and `AXDisclosedRows`, and static text its text as its
  `AXValue` (its label stays), with `AXNumberOfCharacters` and, for
  selectable text with a selection, `AXSelectedTextRange` / `AXSelectedText`.
  `AXPress` on an element scrolled out of view scrolls it into view before
  its click (a live `NSButton` presses itself).
- **Notifications.** A tree swap posts what changed on the rebuilt elements:
  `AXTitleChanged`, `AXValueChanged` (a field's text, a check, a scroll
  bar), `AXSelectedTextChanged`, `AXSelectedChildrenChanged` /
  `AXSelectedRowsChanged`, `AXRowExpanded` / `AXRowCollapsed` and
  `AXLayoutChanged` (children or scrolling changed).

**CI** (`visual-macos`, *Accessibility from outside the app*): `axprobe`
(`.github/a11y/macos/axprobe.swift`) reads a running `touchdemo` through the
AX API, from its own process, as VoiceOver does: `AXUIElementCreateApplication`,
then `AXWindows`, `AXChildren`, `AXRole`, `AXDescription`, `AXTitle`,
`AXValue`, `AXPosition` / `AXSize`, `AXFocusedUIElement`. The step checks the
window "Stipple Touch", an `AXButton` "Row 0", an `AXTextField` and an
`AXStaticText` "Rows tapped: N", and that the button's frame lies inside the
window's. Then it presses the button with `AXPress`
(`AXUIElementPerformAction`, what VoiceOver's VO-Space sends): the button
must list the action, the call must succeed, and the app must log the tap.

The elements of the controls a click activates (buttons, menu items,
checkboxes, radio buttons, switches, selects, tabs, column headers) are a run-time subclass
of `NSAccessibilityElement` whose `accessibilityPerformPress` clicks the
middle of the element (a pointer move, press and release queued for the
window, delivered by the event loop), so AppKit lists `AXPress` for them.

Reading another app through the AX API needs TCC's accessibility permission
for the reading process. `axprobe` prints `AXIsProcessTrusted()`; when the API
is refused (`kAXErrorAPIDisabled`), the step adds `axprobe` to the system TCC
database (GitHub's macOS runners run with SIP off) and tries again. If it is
still refused, the step passes with a warning and the tree hasn't been read
from outside; the in-process walk (`STIPPLE_COCOA_A11Y=1`) still runs.

**VoiceOver** (`visual-macos`, *Screen reader (VoiceOver)*):
`.github/scripts/voiceover-macos.sh` lets AppleScript control VoiceOver as
VoiceOver Utility's checkbox does (`SCREnableAppleScript` in VoiceOver's
defaults, and `/private/var/db/Accessibility/.VoiceOverAppleScriptEnabled`,
which root can write with SIP off as on GitHub's runners), grants Apple
Events to VoiceOver in the TCC databases for the processes that may run
`osascript` there, and turns off VoiceOver's welcome. Then it starts
`touchdemo` and VoiceOver (`VoiceOverStarter`), and moves VoiceOver's cursor
through the window depth first (`tell vo cursor to move right`, `move into
item`, `move out of item`, or the VO keys through System Events if
AppleScript refuses one), logging each phrase VoiceOver speaks (`content of
last phrase`), until it reaches "Row 0": the phrase must say it is a button.
`perform action` (VO-Space) must then press it: the app logs the tap. Then
the keyboard alone, typed through System Events: Tab twice focuses "Row 0"
(what VoiceOver says then is logged, not required), and Space and Return
must each press it. In CI VoiceOver said "Row 0 button" after Tab and
the app logged both presses. This step is required when the runner lets
AppleScript control VoiceOver. Otherwise the script exits 3 and CI warns.

A further step, *Accessibility depth from outside the app (AX API, values
and scrolling)*, runs `axprobe --depth` on a fresh `touchdemo`: the field's
value is set to "hi" (the app logs it, and it reads back two characters),
its selected range is set and read back, the "Remember" checkbox reads 0,
then 1 after `AXPress` (the app logs it), "Row 2" raises a toast, the list
is an `AXScrollArea` whose scroll bar's value, set to 0.5, scrolls it; an `AXObserver` reports the
notifications it hears. It passes on the runner and is required. Another,
*Title elements, static text values and a press out of view*, runs
`axprobe --links`: the field's `AXTitleUIElement` must be the static text
"Note", "Rows tapped: N" must have its text as its `AXValue`, and `AXPress`
on "Row 20", below the list, must reach the app. It passes on the runner
and is required: the probe read "Note" and "Rows tapped: 0", and the
press brought "Row 20" into view and activated it.

*Range values and a table from outside the app* runs
`axprobe --ranges` on `touchdemo` with `TOUCHDEMO_RANGES`: the slider's
value and bounds, `AXIncrement` and setting its value (the app logs both),
the progress bar's value, the table's row and column counts and `AXRows`,
and a cell's index range; it passes on the runner and is required.

Not covered: the elements are
built again after each tree change (or when the window moves), so an
observer registered on an old element goes quiet; no `AXScrollToVisible`
(see above). The depth checks pass on the runner (required), with the
AppKit-free logic unit-tested on every host; the links (`ax_links.rs`) are
build- and clippy-checked and unit-tested the same way.

## iOS

The view is a `UIAccessibilityContainer` with one `UIAccessibilityElement`
per node (the same element while the node lives, by its
[identity](#identity)): label, value (a field's text), traits, frame in
screen coordinates, and `accessibilityActivate` (VoiceOver's double tap)
pressing the node (with the pointer, placed when the press is delivered: see
[above](#scrolling)). UIKit has no public trait for a text field, so a
field's element adds the traits a `UITextField` reports (the text-entry
trait VoiceOver reads as "text field"). See [the iOS page](platforms/ios.md#accessibility).

**CI** (`visual-ios`, *Accessibility from outside the app (XCUITest)*): an
XCUITest bundle (`.github/a11y/ios`, an Xcode project generated by XcodeGen
on the runner) runs in its own process on the simulator and drives
`touchdemo` through the AX channel VoiceOver uses:

- `XCUIApplication(bundleIdentifier:)` launches the app, and the tree is read:
  the counts of all elements, buttons, static texts and text fields (one),
  and the whole snapshot, printed;
- the "Row 0" button exists, has a frame on screen and is hittable there;
- a tap on it (XCUITest taps at the element's frame) reaches the app: the
  static text "Rows tapped: N" becomes "Rows tapped: N+1";
- the field is found among `textFields`, a tap on it brings up the software
  keyboard, "H" and "i" are tapped on the keyboard's keys (found through
  accessibility too), and the field's value then holds "Hi".

`touchdemo`'s self-test also reads the elements in-process and activates a
row through `accessibilityActivate`, which XCUITest can't call.

VoiceOver's three-finger swipe (`accessibilityScroll:`) on an element
scrolls the innermost scroll container around it along the swipe's axis by
a page (up or left for the next page, the other way in a right-to-left
strip), and VoiceOver says where it is ("Page N of M",
`UIAccessibilityPageScrolledNotification`); it answers NO when nothing can
move, so UIKit tries further up. Unit-tested; XCUITest doesn't exercise it.

A slider is adjustable (`UIAccessibilityTraitAdjustable`): VoiceOver's swipe
up and down call `accessibilityIncrement` / `…Decrement`, which step it; a
slider's and a progress bar's value reads as words ("50%"). Unit-tested;
build-checked only.

A table's element is a data table (`UIAccessibilityContainerDataTable`,
its `accessibilityContainerType` `UIAccessibilityContainerTypeDataTable`):
it, not the view, vends the elements of the nodes inside it, gives its size
(all its rows, the header row and those a virtualized table hasn't built
included), the cell at a row and column and a column's header; each cell
(`UIAccessibilityContainerDataTableCell`) says its `accessibilityRowRange`
and `accessibilityColumnRange`. A control labelled by a caption reads it in
its label (a captioned number input reads "Level", its value "3").
An activation (`accessibilityActivate`) of an element scrolled out of view
scrolls it into view first and taps it where it then is; VoiceOver's cursor
landing on one (`accessibilityElementDidBecomeFocused`) scrolls it into
view. Unit tests cover the table's items, cell lookup and captions.

Two more iOS checks pass in CI and are required.

- *A data table and a caption (XCUITest)* found the "Items" container
  by label, "Item 0" inside it and the "Level" field with value 3. XCUITest
  reported the container as an "other" element. In the app, `touchdemo`
  read the table through Objective-C dispatch and found 21 rows, two
  columns, "Item 0" at row 1, column 0 and the header "Item".
- *Activating a row out of view* called `accessibilityActivate` on "Row 16"
  below the visible list. The list scrolled and the app logged a tap on
  that same row.

Items have no place in their set on iOS (UIAccessibility has no such
property, see [Positions in a set](#positions-in-a-set)).

Not covered: VoiceOver's own gestures and speech aren't exercised.

## Android

The host view's `AccessibilityNodeProvider` gives a virtual view per node:
the closest widget class (`Button`, `EditText`, `TextView`...), text, state
(focused, selected, checked, editable, password), bounds on screen, and
actions (accessibility focus, click, focus, select, set text, and scroll on
every scroll container whose content overflows: a page forward or back,
each offered only while it can go that way, sideways for a horizontal
strip; a container that scrolled sends `TYPE_VIEW_SCROLLED`; and, on API 23
and later, `ACTION_SHOW_ON_SCREEN` on a node inside a container that
scrolls, which scrolls it into view), a slider's, progress bar's or number
input's `RangeInfo` (a slider set with `ACTION_SET_PROGRESS` or stepped by
scroll forward and backward, and `TYPE_VIEW_SELECTED` when it moved), a
scroll bar's (its container's offset: set with `ACTION_SET_PROGRESS`, or
stepped a page by scroll forward and backward), a
table's `CollectionInfo` and its cells' `CollectionItemInfo` (and a list's,
with each item's row: [positions in a set](#positions-in-a-set)), and the caption
a control is labelled by (`setLabeledBy`). A click, focus or select presses
the node with the pointer, brought into view first when it is scrolled out
of it, where the UI thread finds it as it takes the action (see
[above](#scrolling)). See [the Android page](platforms/android.md#accessibility).

Use a dedicated emulator for these tests. Start ordinary touch tests with
TalkBack off because touch exploration changes how Android delivers gestures
such as pinches. The scripts that enable a probe or TalkBack temporarily
replace the enabled services and restore the previous list, accessibility
state and touch exploration setting on exit, including after a failed check.

**CI** (`visual-android`): a small accessibility service stands in for
TalkBack in the checks TalkBack can't be scripted for:
`.github/a11y/android` (built with javac, d8 and aapt like the app, no
Gradle). `test-probe.sh` installs it and turns it on with
`settings put secure enabled_accessibility_services`, exactly how TalkBack is
enabled; it runs in its own process and reaches the app only through the
system's accessibility framework. It:

- walks the active window's node tree and logs each node (class, text,
  bounds, visibility, actions): the button "Tap me" (`android.widget.Button`
  with a click action) and the field (`EditText`, editable, with set text);
- moves accessibility focus to every node TalkBack would stop on (visible,
  and clickable, editable or with something to say), one at a time in
  reading order, and checks after each that the window's accessibility focus
  (`findFocus(FOCUS_ACCESSIBILITY)`) is on that node, and that
  `TYPE_VIEW_ACCESSIBILITY_FOCUSED` events came;
- clicks "Tap me" with `ACTION_CLICK` (TalkBack's double tap): the app logs
  the tap, and `TYPE_VIEW_CLICKED` comes;
- sets the field's text with `ACTION_SET_TEXT`: the app logs it, and the
  field's node reads it back;
- sends `ACTION_SCROLL_FORWARD` to the vertical list and checks the app
  logged a positive scroll offset. This passed on the API 34 emulator.
- reads `androiddemo`'s "Volume" slider (a `SeekBar` with a `RangeInfo` of
  0..1 at 0.5), sets it to a quarter with `ACTION_SET_PROGRESS` and steps it
  with a scroll forward: the app logs each (passing on the API 34 emulator;
  required).

`test-on-device.sh` also reads the tree with `uiautomator dump` (another
out-of-process client of the same framework) and taps nodes at their bounds.
It reads only the active window, so for the floating text edit menu (a
window of its own) the script enables the probe APK's second service,
`Menu`, which asks for every interactive window
(`flagRetrieveInteractiveWindows`) and clicks an item it finds in any of
them (`getWindows()`) when told to by a broadcast.

`test-fling.sh` has the same `Menu` service flick androiddemo's list with a
gesture of its own (`dispatchGesture`, towards the middle of its rows) and,
the moment the gesture ends, click the row the drag brought to the list's
middle with `ACTION_CLICK`, while the list glides on; the app must tap that
row, try after try (20 in CI, where it is required). A
list only glides with animations on, so the script sets
`animator_duration_scale` to 1 for the check (CI's emulators run with it at
0) and puts it back after. On a local API 34 emulator (arm64), with the
press worked out on Android's main thread as before, 22 of 60 such clicks
tapped the row, 26 a row next to it and 12 nothing; with the UI thread
working it out, 60 of 60 tapped the row (and 60 of 60 where the row was
still clipped by the list's edge and was brought into view first, against
8 of 60 before).

`test-scrollbar.sh` has the `Menu` service act on the list's scroll bar
(see [Scroll bars](#scroll-bars)): `ACTION_SET_PROGRESS` to its start, end
and middle, then a page back and forward; required on API 34.

**TalkBack**: the Google APIs emulator images ship TalkBack from API 33 on
(`/product/app/talkback`; the API 30 image doesn't), so on API 34
`.github/a11y/android/test-talkback.sh` turns TalkBack on, with the probe
service beside it; with TalkBack on, the probe only watches, logging the
app's accessibility events. TalkBack only hears input that goes through the
system's input pipeline (its keyboard interceptor and touch explorer are
input filters there), and `adb shell input` injects past those filters: an
`input tap` with touch exploration on is a plain tap, and `input
keycombination` never reaches TalkBack. So the script makes a virtual
keyboard and touch screen with the shell's `uinput` command and moves
TalkBack's focus with its keyboard command (Alt+Right) or, if that doesn't
reach the app, its swipe right, an item at a time, until its focus lands on
"Tap me" (a `TYPE_VIEW_ACCESSIBILITY_FOCUSED` event with that text). On the
way its focus must stop on a plain label ("Running for N s" and the like):
TalkBack reads a focusable node's children that can't act as part of it, so
the host view's node (the window) isn't focusable to accessibility, though
the view takes input focus; when it was, the labels got no stops. Then
TalkBack's click (Alt+Enter, or a double tap) must reach the app. The
notification permission is granted up front to the demo and to TalkBack,
whose dialogs otherwise come up in front of the app and hold TalkBack's
focus. On a failure the script logs the windows, the resumed activity and
`dumpsys accessibility` (the accessibility focused window). TalkBack's speech
isn't read (the emulator may have no voice). The check passes in CI and is
required.

TalkBack's speech and explore-by-touch gestures remain untested.

## Web

An invisible overlay of ARIA elements mirrors the tree over the canvas, an
element per node, kept for it by its [identity](#identity) (`u` in the
JSON) wherever it moves. The `visual-web` job's headless Chrome checks it
from the page. A scroll
container's element carries where it is scrolled; when a screen reader moves
focus to a control in it that is scrolled out of view, the page scrolls the
app's container to show it (a wheel at the container's middle), and a click
(a screen reader's activation) on one does so before clicking it where it
then is. ARIA has no scroll role or action, so nothing else is exposed. A
control that controls another has `aria-controls` naming its element, a
tree item its `aria-level`, and an item its `aria-posinset` and
`aria-setsize`. A range's element has `aria-valuenow`,
`aria-valuemin`, `aria-valuemax` and `aria-valuetext` (not settable from a
screen reader: ARIA has no way to), a table's `aria-rowcount` and
`aria-colcount`, a row's and a cell's `aria-rowindex` and `aria-colindex`,
and a captioned control's `aria-labelledby` (its caption's overlay element).
A list whose items hold controls of their own is a `list` of `listitem`s
(see [items holding controls](#items-holding-controls)).
Not yet tried with a screen reader. See [the web page](platforms/web.md#accessibility).

## Linux

X11 and Wayland windows serve their tree over **AT-SPI**, what Orca and the
other Linux screen readers read (`stipple::platform::atspi`, on the
hand-written D-Bus client in `stipple::platform::a11y`; no `libatspi`, `atk`
or `zbus`).

- **Connecting.** On a window's first tree a helper thread finds the
  accessibility bus as `libatspi` does (`atspi/address.rs`), trying each
  in turn until one connects: `$AT_SPI_BUS_ADDRESS`; on X11, the root
  window's `AT_SPI_BUS` property, which `at-spi-bus-launcher` sets on the
  display it serves (read by the X11 backend when it connects, and again
  when the property changes), so an app that can't reach that session bus
  (over `ssh -X`, under `sudo`, in a sandbox) still finds it; then
  `org.a11y.Bus.GetAddress` on the session bus (`$DBUS_SESSION_BUS_ADDRESS`,
  else `$XDG_RUNTIME_DIR/bus`), which starts `at-spi-bus-launcher` when
  needed. With no accessibility bus it gives up quietly and the windows stop
  handing their trees over; startup never waits for it. `NO_AT_BRIDGE=1`
  turns it off, as for GTK. If the
  accessibility bus goes away after it was reached (`at-spi-bus-launcher`
  restarted), the thread keeps the trees, asks for the bus again (which
  starts a new one), reconnects and registers again, waiting 1, 2, 4… up to
  30 seconds between tries.
- **Registering.** It calls `org.a11y.atspi.Socket.Embed` on the registry's
  root, so the app appears among the desktop's applications, and watches
  the registry's name (`NameOwnerChanged` for `org.a11y.atspi.Registry`):
  when `at-spi2-registryd` restarts, the app embeds itself again in the new
  one (once: a registry started by the app's own `Embed` isn't asked twice,
  which would list the app twice). The app's root
  (`/org/a11y/atspi/accessible/root`) has the `Application` role and
  interface (toolkit "Stipple", its version, the id the registry sets) and
  the windows' frames as its children; the app's name is the program's.
- **Serving.** The thread answers calls itself, from the latest tree each
  window handed over (a swap clones the tree into an `Arc`, and is skipped
  when nothing changed), so the UI thread is only involved in actions. A
  node's object path is its [identity](#identity) (`…/w{window}_{hex}`), so it
  keeps its path across rebuilds however the nodes around it change, and a
  call on a path whose node went fails with `UnknownObject`. Every node has
  `Accessible` (role, name, parent, children, index in parent, state,
  attributes, interfaces, relations) and `Component` (extents in
  screen, window and parent coordinates, `Contains`, `GetAccessibleAtPoint`
  to the deepest node, `GrabFocus` for fields and items). Buttons, menu
  items, checkboxes, radio buttons, switches, selects, tabs, column headers and list and
  tree items have `Action` with one "click", which clicks the middle of the
  node on the UI thread (handed over through the loop's wake, as UIA's Invoke
  on Windows). **A call that asks for an action (a click, a focus, a caret
  or selection set, a text or a value set, a scroll) answers once the UI
  thread has taken the action**, waiting a quarter of a second at most:
  the UI thread works out where the node is as it takes the action, from
  the frame on screen then, so a node gone by then answers `false` (a
  value set, which returns nothing, `UnknownObject`) instead of `true` for
  an action that did nothing. While it waits the bus thread holds nothing
  the UI thread takes (the bridge's lock is free, the writer isn't held)
  and the UI thread never waits for the bus thread, so neither holds the
  other up; a UI thread busier than that (a long frame) gets the call
  answered as before, and the action delivered when it gets to it.
  Labels, fields, password fields and spin buttons have `Text`
  (the text by character, word, sentence and line; a character asked for
  as a unit is a grapheme cluster, see [Characters](#characters)); fields have
  `EditableText` (setting, inserting or deleting text replaces the field's
  text through the input-method path, after a click to focus it); a slider,
  a progress bar and a spin button have `Value` with their range (setting a
  slider's presses it at the value's place, a spin button's types the
  number; a progress bar's is refused), and a moved one raises
  `object:property-change:accessible-value`. A table has `Table` (its size,
  all its rows; the cell at a row and column; column headers; selected rows)
  and its cells and column headers `TableCell` (position, spans of one, the
  table, the column's header).
- **Scrolling.** A plain scroll container is a scroll pane (`SCROLL_PANE`; a
  list, tree or table keeps its role) with `Action` ("scroll forward",
  "scroll backward": a page) and `Value` (`CurrentValue` its offset in
  logical pixels, 0 to the largest; setting it scrolls there).
  `Component.ScrollTo` and `ScrollToPoint` on a node inside one scroll it
  into view (the least movement that shows it, whatever the type asks).
  A scroll raises `object:property-change:accessible-value`.
- **Toasts.** A toast is a `NOTIFICATION` with the `live` and
  `container-live` attributes `polite`; when one appears, it raises
  `object:announcement` (politeness polite, its message as the data), as
  GTK does for `gtk_accessible_announce`, which Orca speaks.
- **Caret and selection.** A text field's tree node carries its caret and
  selection (byte indices into its text, from the field's editable text,
  as `EditBuffer` has them), so `Text.CaretOffset`, `GetNSelections` and
  `GetSelection` read them in characters. `SetCaretOffset`, `SetSelection`,
  `AddSelection` (when nothing is selected: a field has one selection) and
  `RemoveSelection` move them: a click focuses the field if it hasn't the
  focus, then the field gets `Ime::SetSelection` (`KeyInput::SetSelection`
  for the element; `EditBuffer` selects the range, a plain caret when the
  ends are equal). A field whose name isn't its text (one with an
  `a11y_label`, a password field) carries no caret: its caret reads as the
  end of its text when focused, and the calls that move it are refused.
- **Relations.** `GetRelationSet` gives `labelled-by` on a control that
  names its caption with `Element::labelled_by(id)` and `label-for` on the
  caption (`Element::a11y_id(id)`), the way a `for` attribute ties a label
  to a field on the web: `label(cx, "Note").a11y_id("note")` beside
  `text_field(…).labelled_by("note")`. Ids are matched within the window's
  tree. Nothing is inferred: a label beside a field without them isn't
  related to it (Orca guesses one from the layout, as it does for any
  toolkit). UIA's `LabeledBy`, Android's `setLabeledBy`, the web's
  `aria-labelledby` and macOS's `AXTitleUIElement` follow the same relation.
  The other relations come from the tree too (see
  [Relations](#relations)): `controller-for` / `controlled-by` (a select and
  its open list, a tab and its panel), `member-of` (a radio group, the
  whole group as GTK reports it) and `node-child-of` / `node-parent-of`
  (a tree item's parent), with a tree item's depth as its `level`
  attribute and an item's place in its set as its `posinset` and `setsize`
  ones. An action or `GrabFocus` on a node scrolled out of view brings
  it into view first.
- **Events.** Swapping a tree raises what changed, node by node (each with
  the node of its identity): `object:property-change:accessible-name` (and `…-role`),
  `object:text-changed:delete`/`insert` for text,
  `object:text-caret-moved` (with the new offset) and
  `object:text-selection-changed` for a field's caret and selection,
  `object:state-changed` for
  checked, selected and expanded, `object:children-changed:add`/`remove`, and
  for the focus `object:state-changed:focused` and `focus:`. A window gaining
  or losing the keyboard focus raises `window:activate`/`deactivate` (and its
  frame's `active` state). New and closed windows are children added to and
  removed from the app's root. A swap that adds or removes nodes raises
  `object:children-changed` on their parent for each one (removed from the
  end first, at their old indexes, then added at their new ones; children
  that moved past one another go and come again), so a client's cached
  child lists follow. Nodes are paired by [identity](#identity), so the rows
  a new one pushed down raise nothing.

Screen coordinates on X11 are the window content's position on the root
window (kept up to date from `ConfigureNotify`); Wayland doesn't tell clients
where their windows are, so there they are the window's own.

**CI** (`a11y-dbus`, *Read and drive a running X11 window through AT-SPI*):
in a private session bus (`dbus-run-session`, where `org.a11y.Bus` starts the
accessibility bus and its registry) under Xvfb,
`.github/scripts/atspi-linux.sh` starts `touchdemo` and
`.github/scripts/atspi-walk.py`, a pyatspi client (the library Orca is built
on), from its own process:

- finds `touchdemo` among the registry's applications, with the application
  role and the toolkit name "Stipple", and walks its tree, printing each
  node's role, name, extents on screen and states;
- finds a push button "Row 0", an entry (the text field) and a label
  "Rows tapped: N" under a frame whose parent is the application;
- checks the button's extents are inside the frame's on screen, and that the
  frame's `GetAccessibleAtPoint` at its middle returns it;
- runs the button's "click" action: the app logs the tap, a property-change
  event arrives, and the label reads "Rows tapped: N+1";
- presses Tab (`xdotool`) and gets `object:state-changed:focused` and
  `focus:` for the entry, the only node whose state says focused;
- sets the entry's text through `EditableText`: the app logs it, a
  text-changed event arrives and the entry reads it back;
- reads the entry's caret after the typed text (offset 5), selects "ell"
  (`setSelection(0, 1, 4)`): the entry reports one selection (1, 4) with the
  caret at 4, and `text-selection-changed` and `text-caret-moved` events
  arrive; then `setCaretOffset(2)` moves the caret and clears the selection;
- follows the entry's `labelled-by` relation to its caption "Note" (on
  Linux, `touchdemo` puts a "Note" label beside the field), and the
  caption's `label-for` back to the entry;
- presses Tab again and gets `object:state-changed:focused` and `focus:` for
  the push button "Row 0", whose state says focused; Space and then Enter
  (`xdotool key space`, `Return`) press it, the app logging both taps; and
  Shift+Tab focuses the entry again;
- stops this session's `at-spi2-registryd` (its process found through the
  accessibility bus, never another session's), lets the bus start a new one
  (or starts it), and finds `touchdemo` among the new registry's
  applications again, with its frame and tree.

This required check passed locally under Xvfb (at-spi2-core 2.58,
pyatspi 2.58) and in CI on X11 and headless sway, including caret and
selection events, caption relations, keyboard activation and re-registration.
Without the re-registration the last check fails, as it should. A further
step, *Survive the accessibility bus restarting*
(`.github/scripts/atspi-bus-restart.sh`), kills `at-spi-bus-launcher`
itself, asks for the bus again, and a fresh pyatspi client must find the
app on the new bus; it passes locally and in CI, and is required.
Another, *Scroll panes, a check box and a toast's announcement through
AT-SPI (X11)*, runs the walk with `ATSPI_WALK_DEPTH=1` on a fresh
`touchdemo`: the list of rows is a scroll pane whose "scroll forward" action
scrolls it (the app logs its offset, the pane's `Value` follows, with an
`accessible-value` event), setting its `Value` to 0 scrolls back, and
`ScrollTo` on "Row 20" brings it into view; the strip of chips is a scroll
pane of its own that scrolls; the "Remember" check box's action checks it
(the app logs it; `checked` state and event); and "Row 2"'s action, with
"Row 2" scrolled out of view above the list by then, presses it (the app
logs that row's tap, and it is in view again after) and raises a toast that
arrives as `object:announcement` "Row 2 tapped", with a polite
notification in the tree. It passes locally under Xvfb (at-spi2-core
2.58) and in X11 CI, where it is required. It doesn't run under sway.

The required sway walk uses `wtype` for the keys. A separate sleeping
`wtype` keeps a keyboard on the seat throughout the walk. Otherwise each
keypress creates and destroys the seat's only keyboard, and the press
can arrive before the app binds its new `wl_keyboard`.

**Orca** (`.github/scripts/orca-linux.sh`) runs headless and records each
utterance as `SPEECH OUTPUT`. In CI Orca 50.3 announced the entry after
Tab and "Row 0" after another Tab. Space pressed the button and the app
logged the tap. The optional toast check also passed, with Orca saying
"Row 2 tapped". The script now checks individual
[characters](#characters) as well.

*Relations through AT-SPI* (`.github/scripts/atspi-relations.sh` and
`atspi-relations.py`) opens `widgetsdemo`'s "Size" select by its action and
follows its `controller-for` to its list (and `controlled-by` back), checks
its "Format" chips' `member-of` names the whole group, and in
`mediabrowser`'s folder tree that "Music" is `node-child-of` the root folder
a level up (by their `level` attributes), which is `node-parent-of` it.
*Find the accessibility bus through the X root window*
(`.github/scripts/atspi-x11-bus.sh`) puts the bus's address on the root
window (when the launcher didn't), runs `touchdemo` with no session bus to
ask (no `DBUS_SESSION_BUS_ADDRESS`, an empty `XDG_RUNTIME_DIR`), and a
pyatspi client must find it registered, the bridge saying it took the
address from the property. Both pass locally under Xvfb (at-spi2-core
2.58) and in CI, and are required.

Another, *Range values and a table through AT-SPI (X11)*, runs the walk with
`ATSPI_WALK_RANGES=1` on `touchdemo` with `TOUCHDEMO_RANGES`: the slider's
`Value` (0.5 of 0..1, step 0.05) set to 0.25 moves the app's slider (with an
`accessible-value` event) and the progress bar follows, the spin button's
`Value` (3 of 0..10) set to 7 sets the app's number and its labelled-by
caption is "Level", and the table's `Table` (21 rows, 2 columns; the cell at
row 1, column 0; column 1's header; no cell in a row not built) and a cell's
`TableCell` (its position, its table). It passes locally under Xvfb
(at-spi2-core 2.58) and in CI, and is required.

`a11ydemo serve` still serves a fixed tree over the session bus for the
`dbus-send` checks.

Not covered: no `Hypertext` (links), character extents are the node's box split
evenly (not the glyphs'), a spin button's `Value` has no range, and a
scroll pane's `Value` and its scroll bar children's say the same; nodes
scrolled out of view still say `showing`. The `AT_SPI_BUS` property is read
once at startup and when it changes, not looked up again on each reconnect. The table's selection isn't changed through `Table` (rows are
selected by their own click action).

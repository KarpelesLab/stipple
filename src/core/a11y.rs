//! Accessibility tree: a semantic view of the UI for assistive technologies.
//!
//! [`accessibility_tree`] walks the retained [`LayoutNode`] tree and produces a
//! pruned [`AccessNode`] tree — the platform-neutral abstraction a future
//! AT-SPI (Linux), UI Automation (Windows), or `NSAccessibility` (macOS) backend
//! would expose to screen readers. Each node carries a [`Role`], an accessible
//! `name`, its `bounds`, and whether it currently holds focus.
//!
//! Roles are inferred from how an element behaves: a tap handler makes it a
//! [`Role::Button`], a keyboard/focus handle a [`Role::TextField`], bare text a
//! [`Role::Text`]; the rest are [`Role::Group`] containers (with the tree root
//! reported as the [`Role::Window`]). Interactive nodes absorb their text
//! descendants as their `name`, and purely decorative containers (no name, no
//! children) are dropped, so the tree stays small and meaningful. A list item
//! or a table cell absorbs its content while that is text, and reads as one
//! node named by it; one holding controls of its own (a row's buttons, a
//! cell's check box) exposes its content as its children instead, as a row
//! does its cells, and is named by its label only.
//!
//! Widgets whose semantics can't be inferred (lists, tables, trees, a select,
//! a toolbar) declare them with [`Element::role`](crate::core::Element::role),
//! [`a11y_label`](crate::core::Element::a11y_label) (a name for an element
//! with no text, such as an icon button),
//! [`selected`](crate::core::Element::selected),
//! [`expanded`](crate::core::Element::expanded) and
//! [`checked`](crate::core::Element::checked); a declared role wins over the
//! inferred one. A control names the element that labels it with
//! [`labelled_by`](crate::core::Element::labelled_by) and the label's
//! [`a11y_id`](crate::core::Element::a11y_id), and the element it controls
//! (a combo box's list, a tab's panel) with
//! [`controls`](crate::core::Element::controls); a tree item says its depth
//! with [`a11y_level`](crate::core::Element::a11y_level). A text field's node
//! carries its caret and selection.

use std::collections::HashMap;

mod runs;
pub use runs::AccessTextRun;
pub(crate) use runs::{PlatformRuns, RunSource};

use crate::core::ElementKey;
use crate::core::runtime::{FocusId, LayoutNode, NodeContent, ScrollId, first_text};
use crate::geometry::Rect;

/// Where a scroll container is scrolled, as assistive technologies read it
/// (UIA's Scroll pattern, `AXScrollArea`, Android's scrollable nodes): its
/// offset and range along the axis it scrolls on, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessScroll {
    /// How far it is scrolled from its start (the top, or the leading edge
    /// sideways), `0..=max`.
    pub offset: f64,
    /// The largest offset: the content's length less the viewport's (0 when
    /// it all fits).
    pub max: f64,
    /// The viewport's length along the axis (what a page scrolls).
    pub viewport: f64,
    /// Whether it scrolls sideways rather than up and down.
    pub horizontal: bool,
    /// A sideways strip laid out right to left (its start is on the right).
    pub rtl: bool,
}

/// A value along a range, as assistive technologies read and set it (UIA's
/// RangeValue pattern, AT-SPI's `Value`, `AXValue` with its bounds, iOS's
/// adjustable trait, Android's `RangeInfo`, `aria-valuenow`): a
/// [`slider`](crate::widgets::slider)'s position, a
/// [`progress_bar`](crate::widgets::progress_bar)'s fraction, a
/// [`number_input`](crate::widgets::number_input)'s number. Set with
/// [`Element::a11y_range`](crate::core::Element::a11y_range).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessRange {
    /// The current value, `min..=max`.
    pub value: f64,
    /// The smallest value.
    pub min: f64,
    /// The largest value.
    pub max: f64,
    /// What one increment adds (an arrow key's step); 0 when it has none.
    pub step: f64,
    /// A slider's track runs right to left (its minimum is on the right):
    /// where a value set from a screen reader lands on it.
    pub rtl: bool,
}

// The values are finite (see `AccessRange::between`), so equality is total.
impl Eq for AccessRange {}

impl AccessRange {
    /// The range from `min` to `max` (swapped if reversed), its value at
    /// `min` and no step: set them with [`value`](Self::value) and
    /// [`step`](Self::step). Values that aren't finite read as 0.
    ///
    /// ```
    /// use stipple::core::AccessRange;
    ///
    /// let volume = AccessRange::between(0.0, 100.0).value(35.0).step(5.0);
    /// assert_eq!(volume.fraction(), 0.35);
    /// ```
    pub fn between(min: f64, max: f64) -> Self {
        let (min, max) = (finite(min), finite(max));
        let (min, max) = (min.min(max), min.max(max));
        AccessRange {
            value: min,
            min,
            max,
            step: 0.0,
            rtl: false,
        }
    }

    /// At `value`, clamped to the range (not finite is 0, then clamped).
    pub fn value(mut self, value: f64) -> Self {
        self.value = finite(value).clamp(self.min, self.max);
        self
    }

    /// With `step` as one increment (its absolute value; not finite is 0).
    pub fn step(mut self, step: f64) -> Self {
        self.step = finite(step).abs();
        self
    }

    /// The value as a fraction of the range, `0..=1` (0 for an empty range).
    pub fn fraction(&self) -> f64 {
        let span = self.max - self.min;
        if span > 0.0 {
            ((self.value - self.min) / span).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// `v`, or 0 when it isn't finite.
fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// A table's size, as assistive technologies read it (UIA's Grid and Table
/// patterns, AT-SPI's `Table`, `AXRowCount`, Android's `CollectionInfo`,
/// `aria-rowcount`): all of its rows, the header row and the rows a
/// virtualized table hasn't built included, and its columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AccessTable {
    pub rows: usize,
    pub columns: usize,
    /// How many leading columns stay put while the rest scroll sideways
    /// (see [`TableSpec::frozen_columns`](crate::widgets::TableSpec::frozen_columns)):
    /// bringing a cell of another column into view keeps it clear of them.
    pub frozen: usize,
}

impl AccessTable {
    /// A table of `rows` rows (its header row included) and `columns`
    /// columns.
    pub fn new(rows: usize, columns: usize) -> Self {
        AccessTable {
            rows,
            columns,
            frozen: 0,
        }
    }

    /// Say its first `columns` columns stay put while the others scroll
    /// sideways.
    pub fn frozen_columns(mut self, columns: usize) -> Self {
        self.frozen = columns;
        self
    }
}

/// Where a table's row or cell is: its row among all the table's rows (the
/// header row counts: a [`table`](crate::widgets::table)'s is row 0) and its
/// column (0 for a row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AccessCell {
    pub row: usize,
    pub column: usize,
}

/// Where an item is in its set (a list's items, a tree item and its
/// siblings), for the "3 of 12" a screen reader reads (AT-SPI's `posinset` /
/// `setsize`, UIA's `PositionInSet` / `SizeOfSet`, Android's
/// `CollectionItemInfo`, `aria-posinset` / `aria-setsize`): its index from 0
/// and the set's size, the items a virtualized list hasn't built included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AccessPosition {
    pub index: usize,
    pub count: usize,
}

impl AccessPosition {
    /// Item `index` (from 0) of `count`.
    pub fn new(index: usize, count: usize) -> Self {
        AccessPosition { index, count }
    }
}

/// How a node's text is drawn, for the text attributes a screen reader
/// reports (UIA's `FontName`, `FontSize`, `FontWeight`, `IsItalic`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessFont {
    /// The family, when the text names one (else the app's font's, which
    /// the window's tree fills in where it knows it).
    pub family: Option<String>,
    /// The size, in logical pixels.
    pub size: f64,
    /// The weight (400 regular, 700 bold).
    pub weight: u16,
    pub italic: bool,
}

/// The semantic kind of an [`AccessNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Role {
    /// The top-level window (tree root).
    Window,
    /// A non-interactive container.
    Group,
    /// An activatable control (has a tap handler).
    Button,
    /// An editable text field (focusable / keyboard target).
    TextField,
    /// A run of static text.
    Text,
    /// A list of selectable items (also the open list of a
    /// [`ComboBox`](Role::ComboBox)).
    List,
    /// One item of a [`Role::List`]. Named by its text while its content is
    /// text; one holding controls of its own (a row's buttons) has its
    /// content as its children, and only its label as its name.
    ListItem,
    /// A table / data grid: rows of cells under column headers.
    Table,
    /// One row of a [`Role::Table`], holding [`Role::Cell`]s (or headers).
    Row,
    /// One cell of a table row: named by its text, or holding its content
    /// as its children when that holds a control (a check box), as a
    /// [`ListItem`](Role::ListItem) does.
    Cell,
    /// A column header of a table (often clickable to sort).
    ColumnHeader,
    /// A tree of expandable items.
    Tree,
    /// One item of a [`Role::Tree`].
    TreeItem,
    /// A button that opens a [`List`](Role::List) to pick one value from (a
    /// select). Named by its current value.
    ComboBox,
    /// A numeric field with increment and decrement steps.
    SpinButton,
    /// A box that is checked or not (see [`Element::checked`](crate::core::Element::checked)).
    CheckBox,
    /// One option of a group of which exactly one is picked (a
    /// [`radio`](crate::widgets::radio) or a
    /// [`choice_chips`](crate::widgets::choice_chips) chip); the picked one is
    /// [`checked`](crate::core::Element::checked).
    RadioButton,
    /// An on/off switch (see [`Element::checked`](crate::core::Element::checked)).
    Switch,
    /// A draggable divider between two resizable panes.
    Splitter,
    /// A control that sets a value along a track (a
    /// [`slider`](crate::widgets::slider)): a volume, a playback position.
    /// Named by its [`a11y_label`](crate::core::Element::a11y_label).
    Slider,
    /// How far a task has got (a
    /// [`progress_bar`](crate::widgets::progress_bar)): a read-only
    /// [`range`](AccessNode::range).
    ProgressBar,
    /// A row of command buttons.
    Toolbar,
    /// A visual divider between groups (in a toolbar or menu).
    Separator,
    /// A transient notification (a toast): screen readers announce it.
    Alert,
    /// A menu bar: a row of menu titles.
    MenuBar,
    /// An open menu (a dropdown, submenu or context menu) of
    /// [`MenuItem`](Role::MenuItem)s.
    Menu,
    /// One command of a [`Menu`](Role::Menu), or a title in a
    /// [`MenuBar`](Role::MenuBar).
    MenuItem,
    /// A row of document tabs (a [`tab_bar`](crate::widgets::tab_bar)) holding
    /// [`Tab`](Role::Tab)s.
    TabList,
    /// One tab of a [`TabList`](Role::TabList); the selected one is
    /// [`selected`](crate::core::Element::selected).
    Tab,
    /// A text field whose text is hidden (a
    /// [`password_field`](crate::widgets::password_field)). Its name never
    /// carries the text.
    PasswordField,
    /// A modal dialog asking the user something (a drawn message box).
    Dialog,
    /// A scroll container's scroll bar: one per way it scrolls while its
    /// content overflows, after its content. Its
    /// [`scroll_bar`](AccessNode::scroll_bar) says which way and where it is
    /// (the offset its value, 0 to the largest offset its range).
    ScrollBar,
}

impl Role {
    /// Containers expose their children; the other roles take their name from
    /// their text and absorb their descendants.
    fn is_container(self) -> bool {
        matches!(
            self,
            Role::Window
                | Role::Group
                | Role::List
                | Role::Table
                | Role::Row
                | Role::Tree
                | Role::Toolbar
                | Role::Alert
                | Role::MenuBar
                | Role::Menu
                | Role::TabList
                | Role::Dialog
        )
    }

    /// An item of a list or a table: it reads as one node named by its text
    /// while its content is text, and exposes its content as its children
    /// (as a row its cells) once that holds a control of its own (see
    /// [`content_of_item`]).
    fn is_item(self) -> bool {
        matches!(self, Role::ListItem | Role::Cell)
    }
}

/// Semantics an element declares for assistive technologies: a role overriding
/// the inferred one, a name overriding its text, and item state. Set via
/// [`Element::role`](crate::core::Element::role),
/// [`a11y_label`](crate::core::Element::a11y_label),
/// [`selected`](crate::core::Element::selected),
/// [`expanded`](crate::core::Element::expanded) and
/// [`checked`](crate::core::Element::checked).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Semantics {
    /// The role to report, instead of the inferred one.
    pub role: Option<Role>,
    /// The name to report, instead of the element's text.
    pub label: Option<String>,
    /// Whether this item is selected (list items, rows, tree items).
    pub selected: bool,
    /// For an expandable item, whether it is expanded; `None` if it can't
    /// expand.
    pub expanded: Option<bool>,
    /// For a checkbox or switch, whether it is checked (on); `None` if it
    /// can't be checked.
    pub checked: Option<bool>,
    /// An id other elements' relations name this element by (see
    /// [`labelled_by`](Semantics::labelled_by)).
    pub id: Option<String>,
    /// The [`id`](Semantics::id) of the element that labels this one (a
    /// field's caption).
    pub labelled_by: Option<String>,
    /// The [`id`](Semantics::id) of the element this one controls (see
    /// [`Element::controls`](crate::core::Element::controls)).
    pub controls: Option<String>,
    /// A tree item's depth, 1 at the top (see
    /// [`Element::a11y_level`](crate::core::Element::a11y_level)).
    pub level: Option<usize>,
    /// A text field's hint, read while it's empty (see
    /// [`Element::placeholder`](crate::core::Element::placeholder)).
    pub placeholder: Option<String>,
    /// A text field's hints for the on-screen keyboard (see
    /// [`Element::input_kind`](crate::core::Element::input_kind)).
    pub input: Option<crate::platform::InputHints>,
    /// A press on this element leaves keyboard focus where it is (see
    /// [`Element::keeps_focus`](crate::core::Element::keeps_focus)).
    pub keep_focus: bool,
    /// The element pastes HTML and images too: a paste reads every format
    /// from the system clipboard, not just text (a rich text editor).
    pub rich_paste: bool,
    /// A select's options, for the OS's pop-up button that shows it live
    /// under the native theme (see `core::native_host`).
    pub choices: Option<std::sync::Arc<Choices>>,
    /// A text field's state, for a live OS text control to edit (under
    /// the native theme; see `core::native_host`).
    pub native_text: Option<Box<crate::platform::native::NativeText>>,
    /// The value along a range it shows (see
    /// [`Element::a11y_range`](crate::core::Element::a11y_range)).
    pub range: Option<AccessRange>,
    /// A table's size, for the rows a virtualized table hasn't built (see
    /// [`Element::a11y_table`](crate::core::Element::a11y_table)).
    pub table: Option<AccessTable>,
    /// A table row's index among all its table's rows (see
    /// [`Element::a11y_row`](crate::core::Element::a11y_row)).
    pub row: Option<usize>,
    /// A table cell's (or column header's) column among all its table's
    /// columns (see [`Element::a11y_column`](crate::core::Element::a11y_column)).
    pub column: Option<usize>,
    /// An item's place in its set (see
    /// [`Element::a11y_position`](crate::core::Element::a11y_position)).
    pub position: Option<AccessPosition>,
    /// The label is the text of these text leaves under the element (by
    /// order), a line each: a text view's rows on screen, whose runs it
    /// reports.
    pub text_lines: Option<std::ops::Range<usize>>,
}

/// A select's options as its live OS control shows them: their labels, the
/// chosen one, and the tap handler a pick of each runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choices {
    pub labels: Vec<String>,
    pub selected: Option<usize>,
    /// One per label: what picking it does (the app may refuse it).
    pub picks: Vec<crate::core::runtime::ActionId>,
}

/// A node in the accessibility tree.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessNode {
    /// Who the node is from one tree to the next: its element's identity
    /// (the element's [`key`](crate::core::Element::key), else its path
    /// below the nearest keyed element), so the same element has the same
    /// identity in every frame however the nodes around it change, and no
    /// two nodes of a tree share one. A node that isn't an element of its
    /// own (a scroll bar) takes one made from its element's; the root (the
    /// window) always has the same. What the platforms' screen readers know
    /// a node by, and act on.
    pub identity: ElementKey,
    pub role: Role,
    /// The accessible name (a control's label, or the text itself).
    pub name: String,
    pub bounds: Rect,
    /// Whether this node currently holds keyboard focus.
    pub focused: bool,
    /// Whether this item is selected (see [`Element::selected`](crate::core::Element::selected)).
    pub selected: bool,
    /// Whether this item is expanded, if it can expand.
    pub expanded: Option<bool>,
    /// Whether this checkbox or switch is checked, if it can be.
    pub checked: Option<bool>,
    /// For an editable text field, the caret as a byte index into `name`
    /// (`None` when the name isn't the field's text: a password field, a
    /// field with an [`a11y_label`](crate::core::Element::a11y_label)).
    pub caret: Option<usize>,
    /// For an editable text field, the selected byte range `[start, end)` of
    /// `name`, if any (see [`caret`](AccessNode::caret)); for
    /// [selectable](crate::core::Element::selectable) text, its selection.
    pub text_selection: Option<(usize, usize)>,
    /// The id relations name this node by
    /// ([`Element::a11y_id`](crate::core::Element::a11y_id)).
    pub id: Option<String>,
    /// The id of the node that labels this one
    /// ([`Element::labelled_by`](crate::core::Element::labelled_by)).
    pub labelled_by: Option<String>,
    /// The id of the node this one controls
    /// ([`Element::controls`](crate::core::Element::controls)): a combo box's
    /// open list, a tab's panel. Bridges report the inverse (controlled-by)
    /// on that node.
    pub controls: Option<String>,
    /// A tree item's depth, 1 for the top level
    /// ([`Element::a11y_level`](crate::core::Element::a11y_level)): in a flat
    /// tree (rows of [`Role::TreeItem`] side by side, as
    /// [`tree`](crate::widgets::tree) builds), the item before it one level
    /// up is its parent.
    pub level: Option<usize>,
    /// An item's place in its set, as its widget declares it
    /// ([`Element::a11y_position`](crate::core::Element::a11y_position)):
    /// a virtualized list's or tree's rows. Without it, the bridges count
    /// the item's siblings.
    pub position: Option<AccessPosition>,
    /// A text field's hint
    /// ([`Element::placeholder`](crate::core::Element::placeholder)), which
    /// screen readers read while it's empty.
    pub placeholder: Option<String>,
    /// For a scroll container (an [`Element::scrollable`](crate::core::Element::scrollable)
    /// group, or the list, tree or table around one), where it is scrolled.
    pub scroll: Option<AccessScroll>,
    /// For a scroll container that scrolls both ways (a
    /// [`scroll_both`](crate::widgets::scroll_both) viewport, a
    /// [`table`](crate::widgets::table) wider than its view, a text view's
    /// long lines), where it is scrolled sideways
    /// ([`horizontal`](AccessScroll::horizontal) set); its
    /// [`scroll`](Self::scroll) is then the vertical one. `None` for a
    /// container that scrolls one way only.
    pub scroll_x: Option<AccessScroll>,
    /// For a [`Role::ScrollBar`], the scrolling it shows: its orientation
    /// ([`horizontal`](AccessScroll::horizontal)) and value (the
    /// [`offset`](AccessScroll::offset), from 0 to
    /// [`max`](AccessScroll::max)). Setting it scrolls its container.
    pub scroll_bar: Option<AccessScroll>,
    /// For a slider, a progress bar or a number input, its value along its
    /// range.
    pub range: Option<AccessRange>,
    /// For a [`Role::Table`], how many rows and columns it has.
    pub table: Option<AccessTable>,
    /// For a [`Role::Row`], [`Role::Cell`] or [`Role::ColumnHeader`] in a
    /// table, where it is.
    pub cell: Option<AccessCell>,
    /// For text, a text field or a number input, how its text is drawn
    /// (where it is all drawn alike; see [`text_runs`](Self::text_runs)).
    pub font: Option<AccessFont>,
    /// For rich text, what its runs are built from, on demand.
    pub(crate) runs: Option<std::sync::Arc<RunSource>>,
    /// When a live OS control stands for this node (under
    /// [`Theme::native`](crate::style::Theme::native), in a window that
    /// hosts them), its id: the platform exposes that control here.
    pub native_view: Option<u64>,
    pub children: Vec<AccessNode>,
}

/// The accessible text at or under `node` (a control's label / a field's value).
fn text_of(node: &LayoutNode) -> String {
    let found = if node.semantics.is_some() {
        own_text(node)
    } else {
        first_text(node)
    };
    match found.map(|n| &n.content) {
        // Text cut short with an ellipsis reads in full.
        Some(NodeContent::Text { text, style, .. }) => match style.full() {
            Some(full) => full.to_string(),
            None => style.plain(text, 0..text.len()),
        },
        _ => String::new(),
    }
}

/// The name a screen reader reads for `node`: its label, or its text.
pub(crate) fn name_of(node: &LayoutNode) -> String {
    node.semantics
        .as_ref()
        .and_then(|s| s.label.clone())
        .unwrap_or_else(|| text_of(node))
}

/// The first text under `node`, skipping descendants that are controls of their
/// own (a tree item's disclosure toggle, a checkbox in a row), so an item is
/// named by its label rather than by a glyph.
fn own_text(node: &LayoutNode) -> Option<&LayoutNode> {
    if matches!(node.content, NodeContent::Text { .. }) {
        return Some(node);
    }
    node.children
        .iter()
        .filter(|c| c.action.is_none() && !c.ghost)
        .find_map(own_text)
}

/// Infer a node's role from its interaction handles and content.
fn role_of(node: &LayoutNode) -> Role {
    if let Some(role) = node.semantics.as_ref().and_then(|s| s.role) {
        role
    } else if node.action.is_some() {
        Role::Button
    } else if node.focus.is_some() {
        Role::TextField
    } else if matches!(node.content, NodeContent::Text { .. }) {
        Role::Text
    } else {
        Role::Group
    }
}

/// Scroll container `node`'s [`AccessScroll`], at the offsets the app keeps.
fn scroll_of(node: &LayoutNode, offsets: &HashMap<ScrollId, f64>) -> Option<AccessScroll> {
    let id = node.scroll?;
    let offset = offsets.get(&id).copied().unwrap_or(0.0).max(0.0);
    let max = crate::core::scroll_range(node, offset).max(0.0);
    let b = node.bounds;
    Some(AccessScroll {
        offset: offset.min(max),
        max,
        viewport: if node.scroll_horizontal {
            b.width()
        } else {
            b.height()
        },
        horizontal: node.scroll_horizontal,
        rtl: node.scroll_horizontal && node.rtl,
    })
}

/// Scroll container `node`'s sideways [`AccessScroll`], when it scrolls
/// both ways (see [`AccessNode::scroll_x`]): read as its sideways bar reads
/// it, its viewport its width.
fn scroll_x_of(node: &LayoutNode, offsets: &HashMap<ScrollId, f64>) -> Option<AccessScroll> {
    node.scroll?;
    let id = node.scroll_x?;
    let offset = offsets.get(&id).copied().unwrap_or(0.0).max(0.0);
    let max = crate::core::render::scroll_range_x(node, offset).max(0.0);
    Some(AccessScroll {
        offset: offset.min(max),
        max,
        viewport: node.bounds.width(),
        horizontal: true,
        rtl: node.rtl,
    })
}

/// A list, tree or table scrolls through the scroll container inside it (its
/// body): the first unnamed group with a scroll under `node`, reached through
/// unnamed groups only, gives its scroll (both of them, when it scrolls both
/// ways) to `node` (and is left a plain group, so the one container isn't
/// reported twice).
fn hoist_scroll(node: &mut AccessNode) {
    type Both = (AccessScroll, Option<AccessScroll>);
    fn take(children: &mut [AccessNode]) -> Option<Both> {
        children
            .iter_mut()
            .filter(|c| c.role == Role::Group && c.name.is_empty())
            .find_map(|c| match c.scroll.take() {
                Some(s) => Some((s, c.scroll_x.take())),
                None => take(&mut c.children),
            })
    }
    if node.scroll.is_none()
        && matches!(node.role, Role::List | Role::Tree | Role::Table)
        && let Some((s, x)) = take(&mut node.children)
    {
        node.scroll = Some(s);
        node.scroll_x = x;
    }
}

/// What [`build`] carries down the tree.
struct Ctx<'a> {
    focused: Option<FocusId>,
    offsets: &'a HashMap<ScrollId, f64>,
}

/// The accessibility node of `node`, the `at.1`th child (ghosts left out)
/// of a node whose element is `at.0`, or the root for `None`.
fn build(node: &LayoutNode, cx: &Ctx<'_>, at: Option<(ElementKey, usize)>) -> AccessNode {
    let focused = cx.focused;
    let is_root = at.is_none();
    // Its element's identity; one the app didn't lower (a modal's scrim)
    // takes one from its place, as an unkeyed element's is.
    let own = node.identity.unwrap_or(match at {
        Some((parent, i)) => ElementKey::child(parent, i),
        None => ElementKey::root(0),
    });
    let role = if is_root { Role::Window } else { role_of(node) };
    // Interactive/text roles take their name from their text and absorb their
    // descendants; containers recurse and expose their meaningful children.
    let label = node.semantics.as_ref().and_then(|s| s.label.clone());
    let (mut caret, mut text_selection) = (None, None);
    // A list item or a table cell holding controls of its own is named, as
    // a row is, by its label only: its text is among its children.
    let content = if role.is_item() {
        content_of_item(node, cx, own)
    } else {
        None
    };
    let (name, children) = if role.is_container() {
        (label.unwrap_or_default(), children_of(node, cx, own))
    } else if let Some(content) = content {
        (label.unwrap_or_default(), content)
    } else {
        let labelled = label.is_some();
        let mut name = label.unwrap_or_else(|| text_of(node));
        // An empty field lays out a single space to keep its line's height
        // (`widgets::text_field`), or its placeholder; a screen reader should
        // read it as empty, not as "space" or as if the hint were typed.
        if !labelled && role == Role::TextField && (name == " " || shows_placeholder(node)) {
            name.clear();
        }
        if !labelled && matches!(role, Role::TextField | Role::SpinButton) {
            (caret, text_selection) = caret_of(node, &name);
        } else if !labelled && role == Role::Text {
            text_selection = read_selection_of(node);
        }
        (name, Vec::new())
    };
    let font = if role.is_container() {
        None
    } else {
        font_of(node, role)
    };
    // Only rich text the node reads as its name has runs.
    let runs = if let Some(sem) = node.semantics.as_ref().filter(|s| s.label.is_some()) {
        sem.text_lines
            .clone()
            .and_then(|lines| runs::lines_source_of(node, lines, &name, font.as_ref()))
    } else {
        runs::source_of(node, role, &name, font.as_ref())
    };
    let sem = node.semantics.as_ref();
    let mut out = AccessNode {
        identity: if is_root { ElementKey::WINDOW } else { own },
        role,
        name,
        bounds: node.bounds,
        focused: node.focus.is_some() && node.focus == focused,
        selected: node.semantics.as_ref().is_some_and(|s| s.selected),
        expanded: node.semantics.as_ref().and_then(|s| s.expanded),
        checked: node.semantics.as_ref().and_then(|s| s.checked),
        caret,
        text_selection,
        id: sem.and_then(|s| s.id.clone()),
        labelled_by: sem.and_then(|s| s.labelled_by.clone()),
        controls: sem.and_then(|s| s.controls.clone()),
        level: sem.and_then(|s| s.level),
        position: sem.and_then(|s| s.position),
        placeholder: sem.and_then(|s| s.placeholder.clone()),
        scroll: scroll_of(node, cx.offsets),
        scroll_x: scroll_x_of(node, cx.offsets),
        scroll_bar: None,
        range: sem
            .and_then(|s| s.range)
            .map(|r| AccessRange { rtl: node.rtl, ..r }),
        // What the table and its rows declare; `number_tables` completes it.
        table: sem.and_then(|s| s.table).filter(|_| role == Role::Table),
        cell: match role {
            Role::Row => sem
                .and_then(|s| s.row)
                .map(|row| AccessCell { row, column: 0 }),
            Role::Cell | Role::ColumnHeader => sem
                .and_then(|s| s.column)
                .map(|column| AccessCell { row: 0, column }),
            _ => None,
        },
        font,
        runs,
        native_view: node.native_a11y.or(node.native_live),
        children,
    };
    // A live OS control speaks for all of it (a button's label too).
    if out.native_view.is_some() {
        out.children.clear();
    }
    // A row's cells are its children, not those of the plain groups that
    // lay them out (a table's strip of the columns scrolling sideways).
    if role == Role::Row {
        out.children = flatten_plain(std::mem::take(&mut out.children));
    }
    // Its scroll bars, after its content (so the content keeps its places):
    // a container's, and a text view's (read as one text node, with its two).
    if role.is_container() || role == Role::Text {
        out.children.extend(scroll_bars_of(node, own, cx.offsets));
    }
    hoist_scroll(&mut out);
    hand_down_label(&mut out);
    out
}

/// `nodes`, with each plain group among them (unnamed, nothing about it
/// but its children) replaced by its children, all the way down.
fn flatten_plain(nodes: Vec<AccessNode>) -> Vec<AccessNode> {
    let mut out = Vec::with_capacity(nodes.len());
    for n in nodes {
        let plain = n.role == Role::Group
            && n.name.is_empty()
            && n.scroll.is_none()
            && n.scroll_x.is_none()
            && n.id.is_none()
            && n.labelled_by.is_none()
            && n.controls.is_none()
            && n.native_view.is_none();
        if plain {
            out.extend(flatten_plain(n.children));
        } else {
            out.push(n);
        }
    }
    out
}

/// The accessibility nodes of `node`'s children (ghosts left out, the ones
/// with nothing to say dropped), `node`'s element being `own`.
fn children_of(node: &LayoutNode, cx: &Ctx<'_>, own: ElementKey) -> Vec<AccessNode> {
    node.children
        .iter()
        .filter(|c| !c.ghost)
        .enumerate()
        .map(|(i, c)| build(c, cx, Some((own, i))))
        .filter(|a| !a.is_prunable())
        .collect()
}

/// The content of the list item or table cell `node` (its element `own`)
/// as its children, when it holds a control of its own: a plain list's row
/// of buttons, a selectable row's delete button, a cell's check box. They
/// come through the plain groups that lay them out, as a row's cells do,
/// with the item's text beside them; the item keeps its own place (its
/// position in its set, its selection, its tap). `None` for content that is
/// only text (and decoration): the item then reads as one node named by
/// that text, its content absorbed.
fn content_of_item(node: &LayoutNode, cx: &Ctx<'_>, own: ElementKey) -> Option<Vec<AccessNode>> {
    let content = flatten_plain(children_of(node, cx, own));
    content.iter().any(holds_control).then_some(content)
}

/// The name the content `el` of a list item or a table cell gives the item
/// a widget wraps it in (a `virtual_list` row, a `table` cell): the
/// [`a11y_label`](crate::core::Element::a11y_label) of its top element,
/// when that is no control of its own (a group laying the row out, a text,
/// a picture), taken off it so it isn't read twice. A control keeps its
/// label (a row that is one button reads as that button), and content
/// without one gives none: its item is then named by its text, as before.
pub(crate) fn take_item_label(el: &mut crate::core::Element) -> Option<String> {
    let sem = el.semantics.as_mut()?;
    let plain = matches!(sem.role, None | Some(Role::Group) | Some(Role::Text))
        && el.action.is_none()
        && el.focus.is_none()
        // Named by another's relation, or read as lines of its own.
        && sem.id.is_none()
        && sem.text_lines.is_none();
    if !plain {
        return None;
    }
    let label = sem.label.take()?;
    if *sem == Semantics::default() {
        el.semantics = None;
    }
    Some(label)
}

/// Whether `n` is or holds more than text to read: a control (a button, a
/// field, a check box, a slider…), a list of its own, a progress bar, a
/// scroll bar.
fn holds_control(n: &AccessNode) -> bool {
    !matches!(n.role, Role::Text | Role::Group | Role::Separator)
        || n.children.iter().any(holds_control)
}

/// The scroll bars of scroll container `node` at `offsets`, as
/// [`Role::ScrollBar`] nodes: one each way its content overflows, at the
/// strip the frame drew it in (where a classic bar would be, while an
/// overlay one is hidden).
///
/// Each is known as a part of the container's element `owner`: its vertical
/// bar part 0, its horizontal one part 1.
fn scroll_bars_of(
    node: &LayoutNode,
    owner: ElementKey,
    offsets: &HashMap<ScrollId, f64>,
) -> Vec<AccessNode> {
    if node.scroll.is_none() {
        return Vec::new();
    }
    let look = crate::style::ScrollBarLook::CLASSIC;
    let drawn = [&node.scroll_bar, &node.scroll_bar_x];
    crate::core::scroll_bar::bars(node, offsets, &look)
        .into_iter()
        .zip(drawn)
        .zip(0u64..)
        .filter_map(|((bar, drawn), part)| {
            let (_, g) = bar?;
            let bounds = drawn.as_ref().map_or(g.strip, |b| b.strip);
            Some(AccessNode {
                identity: ElementKey::part(owner, part),
                role: Role::ScrollBar,
                name: String::new(),
                bounds,
                focused: false,
                selected: false,
                expanded: None,
                checked: None,
                caret: None,
                text_selection: None,
                id: None,
                labelled_by: None,
                controls: None,
                level: None,
                position: None,
                placeholder: None,
                scroll: None,
                scroll_x: None,
                range: None,
                table: None,
                cell: None,
                font: None,
                runs: None,
                scroll_bar: Some(AccessScroll {
                    offset: g.offset,
                    max: g.max,
                    viewport: g.viewport,
                    horizontal: g.horizontal,
                    rtl: g.reversed,
                }),
                native_view: None,
                children: Vec::new(),
            })
        })
        .collect()
}

/// A plain unnamed group (a widget's wrapper: a number input's field and
/// steppers) labelled by a caption gives the label to the first control
/// inside it without one, which is what the caption names.
fn hand_down_label(node: &mut AccessNode) {
    fn first_control(n: &mut AccessNode) -> Option<&mut AccessNode> {
        n.children.iter_mut().find_map(|c| {
            if c.role.is_container() {
                first_control(c)
            } else if c.role != Role::Text && c.labelled_by.is_none() {
                Some(c)
            } else {
                None
            }
        })
    }
    if node.role != Role::Group || !node.name.is_empty() || node.labelled_by.is_none() {
        return;
    }
    let id = node.labelled_by.take();
    match first_control(node) {
        Some(c) => c.labelled_by = id,
        None => node.labelled_by = id,
    }
}

/// How the text of `node` (a text, field or number input node) is drawn.
fn font_of(node: &LayoutNode, role: Role) -> Option<AccessFont> {
    if !matches!(
        role,
        Role::Text | Role::TextField | Role::SpinButton | Role::PasswordField
    ) {
        return None;
    }
    let leaf = own_text(node).or_else(|| first_text(node))?;
    let NodeContent::Text { size, style, .. } = &leaf.content else {
        return None;
    };
    let face = style.font.as_ref();
    Some(AccessFont {
        family: face.and_then(|f| f.family_name()).map(str::to_string),
        size: *size,
        weight: style
            .weight
            .or_else(|| face.map(|f| f.style().weight))
            .map_or(400, |w| w.0),
        italic: style
            .italic
            .or_else(|| face.map(|f| f.style().italic))
            .unwrap_or(false),
    })
}

/// Number the rows and cells of every table under `node`: a row's index is
/// the one it declares ([`Element::a11y_row`](crate::core::Element::a11y_row)),
/// else the one after the row before it's (the first is 0); a cell's column
/// is its place among its row's cells and headers. A table's size is the
/// one it declares ([`Element::a11y_table`](crate::core::Element::a11y_table)),
/// else as far as its rows and cells reach.
fn number_tables(node: &mut AccessNode) {
    fn rows_of<'a>(n: &'a mut AccessNode, out: &mut Vec<&'a mut AccessNode>) {
        for c in &mut n.children {
            match c.role {
                Role::Row => out.push(c),
                // A table inside one numbers its own.
                Role::Table => {}
                _ => rows_of(c, out),
            }
        }
    }
    // A row's cells, through the groups that wrap them (a header and its
    // resize handle), in order.
    fn cells_of<'a>(n: &'a mut AccessNode, out: &mut Vec<&'a mut AccessNode>) {
        for c in &mut n.children {
            match c.role {
                Role::Cell | Role::ColumnHeader => out.push(c),
                Role::Group => cells_of(c, out),
                _ => {}
            }
        }
    }
    if node.role == Role::Table {
        let (mut next, mut rows, mut columns) = (0, 0, 0);
        let mut found = Vec::new();
        rows_of(node, &mut found);
        for row in found {
            let index = row.cell.map_or(next, |c| c.row);
            next = index + 1;
            row.cell = Some(AccessCell {
                row: index,
                column: 0,
            });
            let mut cells = Vec::new();
            cells_of(row, &mut cells);
            // A cell that says its column (a table building only the
            // columns in view) sets it; the cells after it follow on.
            let mut column = 0;
            for c in cells {
                let at = c.cell.map_or(column, |c| c.column);
                column = at + 1;
                c.cell = Some(AccessCell {
                    row: index,
                    column: at,
                });
            }
            rows = rows.max(next);
            columns = columns.max(column);
        }
        node.table.get_or_insert(AccessTable::new(rows, columns));
    }
    for c in &mut node.children {
        number_tables(c);
    }
}

/// Whether the field `node` shows its placeholder in place of a value.
fn shows_placeholder(node: &LayoutNode) -> bool {
    matches!(
        own_text(node).map(|n| &n.content),
        Some(NodeContent::Text { style, .. }) if style.placeholder
    )
}

/// The caret and selection of an editable field whose name is `name`: from
/// its editable text leaf (the one carrying a caret), as byte indices into
/// `name`.
fn caret_of(node: &LayoutNode, name: &str) -> (Option<usize>, Option<(usize, usize)>) {
    let Some(leaf) = first_text(node).filter(|l| l.caret.is_some()) else {
        return (None, None);
    };
    let NodeContent::Text { text, .. } = &leaf.content else {
        return (None, None);
    };
    let hint = matches!(&leaf.content, NodeContent::Text { style, .. } if style.placeholder);
    if text != name && !(name.is_empty() && (text == " " || hint)) {
        return (None, None);
    }
    let snap = |i: usize| {
        let mut i = i.min(name.len());
        while !name.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let caret = leaf.caret.map(snap);
    let selection = leaf
        .selection
        .map(|(a, b)| (snap(a.min(b)), snap(a.max(b))))
        .filter(|(a, b)| b > a);
    (caret, selection)
}

/// The selection in read-only, [selectable](crate::core::Element::selectable)
/// text, as byte indices into its accessible name (where rich text's images
/// are their alternative text).
fn read_selection_of(node: &LayoutNode) -> Option<(usize, usize)> {
    let leaf = own_text(node)?;
    let NodeContent::Text { text, style, .. } = &leaf.content else {
        return None;
    };
    let (s, e) = leaf.selection.filter(|_| style.selectable)?;
    let at = |i: usize| {
        let mut i = i.min(text.len());
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        style.plain(text, 0..i).len()
    };
    let (s, e) = (at(s.min(e)), at(s.max(e)));
    (e > s).then_some((s, e))
}

impl AccessNode {
    /// A container with no name and no children carries no semantics, so it can
    /// be dropped from the tree.
    fn is_prunable(&self) -> bool {
        self.role == Role::Group
            && self.name.is_empty()
            && self.children.is_empty()
            && self.native_view.is_none()
    }

    /// Total node count (including this one), for tests/inspection.
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(AccessNode::count).sum::<usize>()
    }

    /// Depth-first iterator visiting this node and all descendants.
    pub fn descendants(&self) -> Vec<&AccessNode> {
        let mut out = vec![self];
        for c in &self.children {
            out.extend(c.descendants());
        }
        out
    }
}

/// Build the accessibility tree for a laid-out UI, marking the node that holds
/// `focused` (if any). The root is reported as a [`Role::Window`]. Scroll
/// containers read as scrolled to their start here (the offsets live in the
/// app: [`App::accessibility_tree`](crate::App::accessibility_tree) has them).
pub fn accessibility_tree(root: &LayoutNode, focused: Option<FocusId>) -> AccessNode {
    accessibility_tree_at(root, focused, &HashMap::new())
}

/// [`accessibility_tree`] with the scroll containers at `offsets`.
pub(crate) fn accessibility_tree_at(
    root: &LayoutNode,
    focused: Option<FocusId>,
    offsets: &HashMap<ScrollId, f64>,
) -> AccessNode {
    let mut tree = build(root, &Ctx { focused, offsets }, None);
    number_tables(&mut tree);
    distinct_identities(&mut tree);
    tree
}

/// Make the identities in `tree` distinct, in tree order: a node whose
/// identity a node before it has (two elements given one key) takes the
/// first part of it no node has yet, so each node keeps the same one from
/// frame to frame while the nodes before it do.
fn distinct_identities(tree: &mut AccessNode) {
    fn walk(n: &mut AccessNode, seen: &mut std::collections::HashSet<ElementKey>) {
        let (given, mut part) = (n.identity, 0);
        while !seen.insert(n.identity) {
            n.identity = ElementKey::part(given, part);
            part += 1;
        }
        for c in &mut n.children {
            walk(c, seen);
        }
    }
    walk(tree, &mut Default::default());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Axis, BoxStyle, Cx, Element, layout};
    use crate::render::Color;
    use crate::style::Theme;

    /// Lay a small interactive view out and return its accessibility tree.
    fn tree(focused: Option<FocusId>) -> AccessNode {
        let theme = Theme::light();
        let mut cx = Cx::<()>::new(&theme);
        let field = Element::stack(
            Axis::Horizontal,
            vec![Element::text("hello", 14.0, Color::BLACK)],
        )
        .on_key(&mut cx, |_: &mut (), _| {});
        let button = Element::stack(
            Axis::Horizontal,
            vec![Element::text("OK", 14.0, Color::BLACK)],
        )
        .on_tap(&mut cx, |_: &mut ()| {});
        let root = Element::stack(
            Axis::Vertical,
            vec![Element::text("Title", 18.0, Color::BLACK), field, button],
        )
        .fill(Color::WHITE)
        .padding(crate::geometry::Insets::uniform(4.0));
        let laid = layout(&root, Rect::from_xywh(0.0, 0.0, 200.0, 120.0), None);
        accessibility_tree(&laid, focused)
    }

    #[test]
    fn derives_roles_and_names() {
        let a = tree(None);
        assert_eq!(a.role, Role::Window);
        // The root exposes: a Title (Text), the field (TextField), the button.
        let roles: Vec<Role> = a.children.iter().map(|c| c.role).collect();
        assert_eq!(roles, vec![Role::Text, Role::TextField, Role::Button]);
        assert_eq!(a.children[0].name, "Title");
        assert_eq!(a.children[1].name, "hello"); // field value
        assert_eq!(a.children[2].name, "OK"); // button label
        // Interactive nodes absorbed their text children.
        assert!(a.children[1].children.is_empty());
        assert!(a.children[2].children.is_empty());
    }

    #[test]
    fn marks_the_focused_field() {
        // Focus the text field (the only focusable, id 0).
        let a = tree(Some(FocusId(0)));
        let field = a
            .descendants()
            .into_iter()
            .find(|n| n.role == Role::TextField)
            .unwrap();
        assert!(field.focused);
        // Nothing else is focused.
        assert_eq!(a.descendants().iter().filter(|n| n.focused).count(), 1);
    }

    #[test]
    fn an_empty_text_field_reads_as_empty() {
        let theme = Theme::light();
        let mut cx = Cx::<crate::widgets::TextInput>::new(&theme);
        let empty = crate::widgets::TextInput::default();
        let field = crate::widgets::text_field(&mut cx, &empty, |s| s);
        let root = Element::stack(Axis::Vertical, vec![field]);
        let laid = layout(&root, Rect::from_xywh(0.0, 0.0, 200.0, 40.0), None);
        let a = accessibility_tree(&laid, None);
        let field = a
            .descendants()
            .into_iter()
            .find(|n| n.role == Role::TextField)
            .unwrap();
        assert_eq!(field.name, "");
    }

    #[test]
    fn scroll_containers_say_where_they_are_scrolled() {
        let theme = Theme::light();
        let mut cx = Cx::<()>::new(&theme);
        let rows = |cx: &mut Cx<()>| {
            (0..10)
                .map(|i| {
                    Element::text(format!("Row {i}"), 14.0, Color::BLACK)
                        .height(20.0)
                        .on_tap(cx, |_: &mut ()| {})
                })
                .collect::<Vec<_>>()
        };
        let plain = cx.register_scroll();
        let in_list = cx.register_scroll();
        let scroller = Element::stack(Axis::Vertical, rows(&mut cx))
            .height(100.0)
            .scrollable(plain);
        let list = Element::stack(
            Axis::Vertical,
            vec![
                Element::stack(Axis::Vertical, rows(&mut cx))
                    .height(50.0)
                    .scrollable(in_list),
            ],
        )
        .role(Role::List);
        let root = Element::stack(Axis::Vertical, vec![scroller, list]);
        let mut laid = layout(&root, Rect::from_xywh(0.0, 0.0, 200.0, 400.0), None);
        let mut offsets = HashMap::from([(plain, 30.0), (in_list, 500.0)]);
        crate::core::apply_scroll(&mut laid, &mut offsets);
        let a = accessibility_tree_at(&laid, None, &offsets);
        let group = &a.children[0];
        assert_eq!(group.role, Role::Group);
        let s = group.scroll.expect("a plain scroll container scrolls");
        assert_eq!((s.offset, s.max, s.viewport), (30.0, 100.0, 100.0));
        assert!(!s.horizontal);
        // The list takes its body's scroll (clamped to its end), and the
        // body's group doesn't report it again.
        let list = &a.children[1];
        assert_eq!(list.role, Role::List);
        let s = list.scroll.expect("the list scrolls");
        assert_eq!((s.offset, s.max), (150.0, 150.0));
        assert!(
            list.descendants()
                .iter()
                .skip(1)
                .all(|n| n.scroll.is_none())
        );
        // Without the app's offsets, it reads as at its start.
        let fresh = accessibility_tree(&laid, None);
        assert_eq!(fresh.children[0].scroll.map(|s| s.offset), Some(0.0));
    }

    #[test]
    fn an_item_holding_controls_exposes_its_content() {
        let theme = Theme::light();
        let mut cx = Cx::<()>::new(&theme);
        let text = |t: &str| Element::text(t, 14.0, Color::BLACK);
        // Text only: one item, named by its first text.
        let plain = Element::stack(
            Axis::Horizontal,
            vec![Element::stack(
                Axis::Vertical,
                vec![text("Song"), text("Artist")],
            )],
        )
        .role(Role::ListItem)
        .a11y_position(0, 2);
        // A button beside the text: the item holds the text and the button,
        // through the group that lays them out, and keeps its place.
        let play =
            Element::stack(Axis::Horizontal, vec![text("Play")]).on_tap(&mut cx, |_: &mut ()| {});
        let with_button = Element::stack(
            Axis::Horizontal,
            vec![Element::stack(
                Axis::Horizontal,
                vec![text("Other song"), play],
            )],
        )
        .role(Role::ListItem)
        .a11y_position(1, 2)
        .selected(true);
        // A cell holding a check box.
        let done = Element::stack(Axis::Horizontal, vec![text("Done")])
            .role(Role::CheckBox)
            .checked(true)
            .on_tap(&mut cx, |_: &mut ()| {});
        let cell = Element::stack(Axis::Horizontal, vec![done]).role(Role::Cell);
        let list = Element::stack(Axis::Vertical, vec![plain, with_button]).role(Role::List);
        let row = Element::stack(Axis::Horizontal, vec![cell, text("x").role(Role::Cell)])
            .role(Role::Row);
        let table = Element::stack(Axis::Vertical, vec![row]).role(Role::Table);
        let root = Element::stack(Axis::Vertical, vec![list, table]);
        let laid = layout(&root, Rect::from_xywh(0.0, 0.0, 300.0, 200.0), None);
        let a = accessibility_tree(&laid, None);

        let items = &a.children[0].children;
        assert_eq!(items[0].name, "Song");
        assert!(items[0].children.is_empty());
        let item = &items[1];
        assert_eq!(item.role, Role::ListItem);
        assert_eq!(item.name, "", "its text is among its children");
        assert!(item.selected);
        assert_eq!(item.position, Some(AccessPosition::new(1, 2)));
        let content: Vec<_> = item
            .children
            .iter()
            .map(|c| (c.role, c.name.as_str()))
            .collect();
        assert_eq!(
            content,
            [(Role::Text, "Other song"), (Role::Button, "Play")]
        );

        let cells = &a.children[1].children[0].children;
        assert_eq!(cells[0].role, Role::Cell);
        assert_eq!(cells[0].children.len(), 1);
        assert_eq!(cells[0].children[0].role, Role::CheckBox);
        assert_eq!(cells[0].children[0].checked, Some(true));
        assert_eq!(cells[0].cell, Some(AccessCell { row: 0, column: 0 }));
        assert_eq!((cells[1].name.as_str(), cells[1].children.len()), ("x", 0));
        assert_eq!(cells[1].cell, Some(AccessCell { row: 0, column: 1 }));
    }

    #[test]
    fn an_items_content_gives_it_its_label_unless_it_is_a_control() {
        let theme = Theme::light();
        let mut cx = Cx::<()>::new(&theme);
        let text = |t: &str| Element::text(t, 14.0, Color::BLACK);
        // A group laying out a card: its label goes, and nothing is left
        // declared on it.
        let mut card = Element::stack(Axis::Horizontal, vec![text("a")]).a11y_label("Card 1");
        assert_eq!(take_item_label(&mut card).as_deref(), Some("Card 1"));
        assert!(card.semantics.is_none());
        // A text, or a group declared one, gives its label too.
        let mut note = text("Note").a11y_label("First note");
        assert_eq!(take_item_label(&mut note).as_deref(), Some("First note"));
        let mut group = Element::stack(Axis::Vertical, vec![])
            .role(Role::Group)
            .a11y_label("Tile");
        assert_eq!(take_item_label(&mut group).as_deref(), Some("Tile"));
        assert_eq!(
            group.semantics.as_ref().and_then(|s| s.role),
            Some(Role::Group)
        );
        // A control keeps its own: a button, a declared check box, a field.
        let mut tap = text("Open")
            .a11y_label("Open card")
            .on_tap(&mut cx, |_: &mut ()| {});
        assert_eq!(take_item_label(&mut tap), None);
        assert_eq!(
            tap.semantics.as_ref().and_then(|s| s.label.as_deref()),
            Some("Open card")
        );
        let mut check = text("Done").role(Role::CheckBox).a11y_label("Done");
        assert_eq!(take_item_label(&mut check), None);
        let mut field = text("x")
            .a11y_label("Name")
            .on_key(&mut cx, |_: &mut (), _| {});
        assert_eq!(take_item_label(&mut field), None);
        // So does one another element is labelled by; and content with
        // no label gives none.
        let mut caption = text("Due").a11y_label("Due date").a11y_id("due");
        assert_eq!(take_item_label(&mut caption), None);
        assert_eq!(take_item_label(&mut text("Row 3")), None);
    }

    #[test]
    fn prunes_decorative_containers() {
        // A panel wrapping an empty decorative box plus a label.
        let root = Element::stack(
            Axis::Vertical,
            vec![
                Element::boxed(BoxStyle::default()).width(10.0).height(10.0), // decorative
                Element::text("Label", 14.0, Color::BLACK),
            ],
        );
        let laid = layout(&root, Rect::from_xywh(0.0, 0.0, 100.0, 100.0), None);
        let a = accessibility_tree(&laid, None);
        // Only the text survives; the empty box is pruned.
        assert_eq!(a.children.len(), 1);
        assert_eq!(a.children[0].role, Role::Text);
    }
}

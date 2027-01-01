//! Input-method support for the focused text field: the underline under its
//! composition (preedit) text, and the [`ImeState`] the window passes to the
//! input method (where the caret is, and the text around it).

use crate::core::runtime::{FocusId, LayoutNode, NodeContent, find_focus, first_text};
use crate::geometry::Rect;
use crate::platform::ImeState;
use crate::render::{Color, Font, Scene};

/// Whether focusable `node` is text entry by what it is: it has no role of
/// its own or a field's (a text field, a spin button, a password field),
/// not read-only text's (a `text_view`, whose lines take the pointer to
/// select) nor a list's, a table's or a tree's taking focus as a whole, and
/// it takes no tap (a select's button). The same test the focus overlay
/// uses to draw a caret.
pub(crate) fn is_text_entry(node: &LayoutNode) -> bool {
    let entry = node
        .semantics
        .as_ref()
        .and_then(|s| s.role)
        .is_none_or(|r| {
            matches!(
                r,
                crate::core::a11y::Role::TextField
                    | crate::core::a11y::Role::SpinButton
                    | crate::core::a11y::Role::PasswordField
            )
        });
    entry && node.action.is_none()
}

/// The focused node's editable text leaf, if the focused element is text
/// entry ([`is_text_entry`]).
pub(crate) fn entry_leaf(tree: &LayoutNode, focused: FocusId) -> Option<&LayoutNode> {
    let node = find_focus(tree, focused)?;
    if !is_text_entry(node) {
        return None;
    }
    let leaf = first_text(node)?;
    // Only an editable leaf (one that carries a caret) takes text input.
    leaf.caret.is_some().then_some(leaf)
}

/// The same visual line, shaping, alignment and bidi stops as the
/// painted caret. Measuring a prefix misses wraps and reordered runs.
fn caret_rect(leaf: &LayoutNode, font: Option<&Font>, i: usize) -> Option<Rect> {
    let NodeContent::Text { size, .. } = &leaf.content else {
        return None;
    };
    let bounds = leaf.text_rect();
    let Some(layout) = crate::core::leaf_layout(leaf, font) else {
        return Some(Rect::from_xywh(bounds.min_x(), bounds.min_y(), 2.0, *size));
    };
    Some(layout_caret(&layout, bounds, *size, i))
}

fn layout_caret(layout: &crate::render::TextLayout<'_>, bounds: Rect, size: f64, i: usize) -> Rect {
    let point = layout.caret_position(i);
    let x = (bounds.min_x() + point.x)
        .clamp(bounds.min_x(), (bounds.max_x() - 1.0).max(bounds.min_x()));
    let h = layout.line_height(layout.line_of(i));
    Rect::from_xywh(
        x,
        bounds.min_y() + point.y,
        2.0,
        if h > 0.0 { h } else { size },
    )
}

/// The inputs to a focused text field's layout. Keep the text in the
/// keyboard's document, since it can edit and ask for geometry
/// before the next view update.
#[cfg(any(target_os = "ios", target_os = "android", test))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ImeGeometry {
    bounds: Rect,
    transform: crate::geometry::Affine,
    font: Font,
    size: f64,
    direction: crate::render::TextDirection,
    wrap: bool,
    rtl: bool,
}

#[cfg(any(target_os = "ios", target_os = "android", test))]
impl ImeGeometry {
    fn for_leaf(
        leaf: &LayoutNode,
        font: Option<&Font>,
        transform: crate::geometry::Affine,
    ) -> Option<Self> {
        let NodeContent::Text {
            size,
            style,
            direction,
            ..
        } = &leaf.content
        else {
            return None;
        };
        Some(Self {
            bounds: leaf.text_rect(),
            transform,
            font: style.resolve(font)?,
            size: *size,
            direction: *direction,
            wrap: leaf.wrap,
            rtl: leaf.rtl,
        })
    }

    fn layout<'a>(&self, text: &'a str) -> Option<crate::render::TextLayout<'a>> {
        super::render::text_layout(
            &super::TextStyle::default(),
            Some(&self.font),
            text,
            self.size,
            self.direction,
            self.wrap,
            self.bounds.width(),
            self.rtl,
        )
    }

    #[cfg(any(target_os = "android", test))]
    pub(crate) fn insertion_marker(&self, text: &str, byte: usize) -> Option<(Rect, f64, bool)> {
        let layout = self.layout(text)?;
        let line = layout.line_of(byte);
        let caret = layout_caret(&layout, self.bounds, self.size, byte);
        let baseline = self.transform.apply(crate::geometry::Point::new(
            caret.min_x(),
            caret.min_y() + layout.line_ascent(line),
        ));
        Some((
            self.transform.map_rect(caret),
            baseline.y,
            layout.line_is_rtl(line),
        ))
    }
}

#[cfg(any(target_os = "ios", test))]
impl ImeGeometry {
    pub(crate) fn caret(&self, text: &str, byte: usize) -> Option<Rect> {
        let layout = self.layout(text)?;
        Some(
            self.transform
                .map_rect(layout_caret(&layout, self.bounds, self.size, byte)),
        )
    }

    pub(crate) fn selection(
        &self,
        text: &str,
        lo: usize,
        hi: usize,
    ) -> Vec<crate::render::SelectionFragment> {
        let Some(layout) = self.layout(text) else {
            return vec![];
        };
        let mut spans = layout.selection_fragments(lo, hi);
        let origin = crate::geometry::Vec2::new(self.bounds.min_x(), self.bounds.min_y());
        for span in &mut spans {
            span.rect = self.transform.map_rect(span.rect.translate(origin));
        }
        spans
    }

    fn local(&self, point: crate::geometry::Point) -> Option<crate::geometry::Point> {
        let point = self.transform.inverse()?.apply(point);
        Some(crate::geometry::Point::new(
            point.x - self.bounds.min_x(),
            point.y - self.bounds.min_y(),
        ))
    }

    pub(crate) fn nearest(&self, text: &str, point: crate::geometry::Point) -> Option<usize> {
        Some(self.layout(text)?.index_at(self.local(point)?))
    }

    pub(crate) fn character(
        &self,
        text: &str,
        point: crate::geometry::Point,
    ) -> Option<std::ops::Range<usize>> {
        self.layout(text)?.character_range_at(self.local(point)?)
    }
}

/// Underline the focused field's composition text, one stroke per line it
/// spans. Drawn after the focus overlay, in `color` (the text color).
pub(crate) fn paint_preedit(
    tree: &LayoutNode,
    focused: FocusId,
    scene: &mut Scene,
    font: Option<&Font>,
    color: Color,
) {
    if native_focused(tree, Some(focused)) {
        return;
    }
    let Some(leaf) = entry_leaf(tree, focused) else {
        return;
    };
    let (Some((s, e)), NodeContent::Text { text, .. }) = (leaf.preedit, &leaf.content) else {
        return;
    };
    // Drawn where the text is drawn: transformed as it is, and cut by the
    // clips around it (a field scrolled partly out of its list).
    let Some(at) = crate::core::highlight::Drawn::find(tree, &|n| std::ptr::eq(n, leaf)) else {
        return;
    };
    let Some(layout) = crate::core::leaf_layout(leaf, font) else {
        return;
    };
    let bounds = leaf.text_rect();
    at.over(scene, |scene| {
        for rect in layout.selection_rects(s, e.min(text.len())) {
            scene.fill_rect(
                Rect::from_xywh(
                    bounds.min_x() + rect.min_x(),
                    bounds.min_y() + rect.max_y() - 2.0,
                    rect.width(),
                    1.5,
                ),
                color,
            );
        }
    });
}

/// Whether the focused element is a live OS text control (see
/// `core::native_host`): the OS's own text input edits it, and the window's
/// input method, on-screen keyboard and secure entry for the app's view
/// stay off.
pub(crate) fn native_focused(tree: &LayoutNode, focused: Option<FocusId>) -> bool {
    focused
        .and_then(|f| find_focus(tree, f))
        .is_some_and(|n| n.native_live.is_some())
}

/// Whether the focused element is a password field: one whose text must not
/// go through an input method (it would see, and may learn, the password).
/// A live OS one keeps its keystrokes to itself (`NSSecureTextField`).
pub(crate) fn secure_focused(tree: &LayoutNode, focused: Option<FocusId>) -> bool {
    !native_focused(tree, focused)
        && focused
            .and_then(|f| find_focus(tree, f))
            .and_then(|n| n.semantics.as_ref())
            .and_then(|s| s.role)
            == Some(crate::core::a11y::Role::PasswordField)
}

/// The focused text field's hints for the on-screen keyboard, or `None` when
/// the focused element doesn't take text. A password field's are marked
/// secure.
pub(crate) fn input_hints(
    tree: &LayoutNode,
    focused: Option<FocusId>,
) -> Option<crate::platform::InputHints> {
    if native_focused(tree, focused) {
        return None;
    }
    let focused = focused?;
    entry_leaf(tree, focused)?;
    let node = find_focus(tree, focused)?;
    let semantics = node.semantics.as_ref();
    let mut hints = semantics.and_then(|s| s.input).unwrap_or_default();
    hints.secure = semantics.and_then(|s| s.role) == Some(crate::core::a11y::Role::PasswordField);
    Some(hints)
}

/// The focused text field's caret rectangle (the start of the composition
/// while composing) in window coordinates, and the field's box: what is
/// scrolled into view while it has focus. `None` when the focused element
/// doesn't take text.
pub(crate) fn focused_caret(
    tree: &LayoutNode,
    focused: Option<FocusId>,
    font: Option<&Font>,
) -> Option<(Rect, Rect, usize)> {
    let focused = focused?;
    let leaf = entry_leaf(tree, focused)?;
    let NodeContent::Text { text, .. } = &leaf.content else {
        return None;
    };
    let caret = leaf.caret.unwrap_or(text.len()).min(text.len());
    let at = leaf.preedit.map_or(caret, |(s, _)| s);
    let rect = caret_rect(leaf, font, at)?;
    let field = find_focus(tree, focused).map_or(leaf.bounds, |n| n.bounds);
    Some((rect, field, at))
}

/// What the input method should know about the focused field, or `None` when
/// the focused element doesn't take text (which disables the IME). A
/// password field takes text without one, so it gets `None` too.
pub(crate) fn ime_state(
    tree: &LayoutNode,
    focused: Option<FocusId>,
    font: Option<&Font>,
) -> Option<ImeState> {
    if secure_focused(tree, focused) || native_focused(tree, focused) {
        return None;
    }
    let leaf = entry_leaf(tree, focused?)?;
    let NodeContent::Text { text, .. } = &leaf.content else {
        return None;
    };
    // The candidate window goes by the start of the composition, else the caret.
    let caret = leaf.caret.unwrap_or(text.len()).min(text.len());
    let at = leaf.preedit.map_or(caret, |(s, _)| s);
    let (_, transform, _) = crate::core::node_to_window(tree, &|n| std::ptr::eq(n, leaf))?;
    let cursor_area = transform.map_rect(caret_rect(leaf, font, at)?);
    // The text without the preedit, and the caret and anchor in it.
    let (surrounding, cursor, anchor) = match leaf.preedit {
        Some((s, e)) if e <= text.len() && s <= e => {
            let mut t = text[..s].to_string();
            t.push_str(&text[e..]);
            (t, s, s)
        }
        // An empty field shows a lone space, to keep its height, with the
        // caret before it: that is no text. (Without this the input method
        // would see " " until a composition starts and "" while it runs,
        // which reads as the App changing the text under it.)
        _ if text == " " && caret == 0 && leaf.selection.is_none() => (String::new(), 0, 0),
        _ => {
            let anchor = match leaf.selection {
                Some((a, b)) if b == caret => a,
                Some((a, b)) if a == caret => b,
                _ => caret,
            };
            (text.clone(), caret, anchor)
        }
    };
    Some(ImeState {
        #[cfg(any(target_os = "ios", target_os = "android", test))]
        geometry: ImeGeometry::for_leaf(leaf, font, transform).map(std::sync::Arc::new),
        cursor_area,
        surrounding,
        cursor,
        anchor,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Cx, Element, layout};
    use crate::style::Theme;
    use crate::widgets::{EditBuffer, TextInput, text_field};

    fn tree_for(buffer: &EditBuffer) -> (LayoutNode, FocusId) {
        let theme = Theme::light();
        let mut cx: Cx<TextInput> = Cx::new(&theme);
        let mut input = TextInput::new();
        *input.buffer_mut() = buffer.clone();
        let el: Element = text_field(&mut cx, &input, |s| s);
        let tree = layout(&el, Rect::from_xywh(0.0, 0.0, 400.0, 100.0), None);
        let id = tree_focus(&tree).expect("the field is focusable");
        (tree, id)
    }

    fn tree_focus(node: &LayoutNode) -> Option<FocusId> {
        node.focus
            .or_else(|| node.children.iter().find_map(tree_focus))
    }

    #[test]
    fn ime_state_reports_text_without_the_preedit() {
        let mut b = EditBuffer::from_text("abc");
        b.place_caret(1);
        b.set_preedit("xy", Some((1, 1)));
        let (tree, id) = tree_for(&b);
        let leaf = entry_leaf(&tree, id).unwrap();
        assert_eq!(leaf.preedit, Some((1, 3)));
        let state = ime_state(&tree, Some(id), None).unwrap();
        assert_eq!(state.surrounding, "abc");
        assert_eq!((state.cursor, state.anchor), (1, 1));
        // Without a font the x can't be measured, but the area sits in the field.
        assert!(state.cursor_area.min_x() >= leaf.bounds.min_x());
        // Nothing focused: the IME is off.
        assert_eq!(ime_state(&tree, None, None), None);
    }

    #[test]
    fn ime_anchor_follows_visual_lines_bidi_and_transforms() {
        use crate::geometry::Transform;
        let Some(font) = Font::system_default() else {
            return;
        };
        let (_, id) = tree_for(&EditBuffer::from_text(""));
        for (text, caret) in [("one two three four five", 20), ("אבג", 0)] {
            let el = Element::text(text, 16.0, Color::BLACK)
                .width(55.0)
                .wrap()
                .caret(caret)
                .transform(Transform::IDENTITY.translate(23.0, 17.0));
            let mut tree = layout(&el, Rect::from_xywh(10.0, 5.0, 55.0, 160.0), Some(&font));
            tree.focus = Some(id);
            let layout = crate::core::leaf_layout(&tree, Some(&font)).unwrap();
            let drawn = layout.caret_position(caret);
            let bounds = tree.text_rect();
            let state = ime_state(&tree, Some(id), Some(&font)).unwrap();
            if caret == 0 {
                assert!(drawn.x > 10.0);
            } else {
                assert!(drawn.y > 10.0);
            }
            let x = (bounds.min_x() + drawn.x).min(bounds.max_x() - 1.0);
            assert!((state.cursor_area.min_x() - x - 23.0).abs() < 0.01);
            assert!((state.cursor_area.min_y() - bounds.min_y() - drawn.y - 17.0).abs() < 0.01);
        }
    }

    #[test]
    fn keyboard_geometry_uses_the_transformed_layout_and_current_composition() {
        use crate::geometry::{Point, Transform};
        let Some(font) = Font::system_default() else {
            return;
        };
        let (_, id) = tree_for(&EditBuffer::from_text(""));
        let el = Element::text("a", 18.0, Color::BLACK)
            .caret(0)
            .transform(Transform::IDENTITY.translate(40.0, 17.0));
        let mut tree = layout(&el, Rect::from_xywh(10.0, 5.0, 250.0, 120.0), Some(&font));
        tree.focus = Some(id);
        let state = ime_state(&tree, Some(id), Some(&font)).unwrap();
        let geom = state.geometry.as_ref().unwrap();
        assert_eq!(geom.caret("a", 0), Some(state.cursor_area));
        // Android asks for a live marker even between an edit and a paint.
        let mut ed = crate::platform::input_connection::Editor::default();
        assert!(ed.cursor_snapshot(geom).is_none());
        ed.sync(Some(&state));
        ed.set_composing("🎉b");
        ed.set_selection(3, 2).unwrap();
        let snap = ed.cursor_snapshot(geom).unwrap();
        assert_eq!(snap.selection, (3, 2));
        assert_eq!(snap.composition, Some((0, "🎉b".into())));
        assert_eq!(Some(snap.marker.0), geom.caret("🎉ba", "🎉".len()));
        assert!(!snap.marker.2);
        for text in ["", "abc", "אבג"] {
            let (rect, baseline, rtl) = geom.insertion_marker(text, 0).unwrap();
            assert!(
                rect.min_y() < baseline && baseline <= rect.max_y(),
                "{text:?}"
            );
            assert_eq!(rtl, text == "אבג");
        }
        // UIKit can ask about an edit before the app lays it out again.
        let text = "a\nB\u{301}C";
        let spans = geom.selection(text, 2, text.len());
        assert_eq!(spans.len(), 1);
        let rect = spans[0].rect;
        assert!(rect.min_y() > state.cursor_area.min_y());
        let left = Point::new(rect.min_x() + 0.2, rect.min_y() + 1.0);
        let right = Point::new(rect.max_x() - 0.2, rect.min_y() + 1.0);
        assert_eq!(geom.character(text, left), Some(2..5));
        assert_eq!(geom.nearest(text, left), Some(2));
        assert_eq!(geom.nearest(text, right), Some(text.len()));
        assert_eq!(geom.character(text, Point::new(-10.0, -10.0)), None);
    }

    #[test]
    fn ime_state_reports_the_selection_anchor() {
        let mut b = EditBuffer::from_text("hello");
        b.place_caret(1);
        b.extend_to(4);
        let (tree, id) = tree_for(&b);
        let state = ime_state(&tree, Some(id), None).unwrap();
        assert_eq!((state.cursor, state.anchor), (4, 1));
    }
}

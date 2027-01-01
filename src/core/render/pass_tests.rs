//! What measuring keeps within a pass changes no layout: trees laid out
//! and measured with it and without come out the same.

use super::without_kept;
use crate::core::element::{Align, BoxStyle, Element, ElementKind};
use crate::core::render::{content_limits, layout, measure, natural_size};
use crate::core::runtime::{LayoutNode, ScrollId};
use crate::geometry::{Insets, Point, Rect, Size};
use crate::layout::{Axis, Track};
use crate::render::{Color, Ellipsis, FlowItem, Font};

/// A small deterministic generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

const WORDS: &[&str] = &[
    "Save",
    "Open the file",
    "A longer sentence that wraps over a few lines when it is narrow",
    "x",
    "",
    "naïve café 😀 👨‍👩‍👧 日本語",
];

fn text(rng: &mut Rng) -> Element {
    let mut el = Element::text(
        rng.pick(WORDS),
        rng.pick(&[11.0, 14.0, 20.0]),
        Color::rgb(0, 0, 0),
    );
    match rng.below(4) {
        0 => el = el.wrap(),
        1 => el = el.ellipsis(rng.pick(&[Ellipsis::End, Ellipsis::Middle])),
        2 => el = el.wrap().max_lines(2),
        _ => {}
    }
    el
}

fn leaf(rng: &mut Rng) -> Element {
    match rng.below(4) {
        0 => {
            let mut el = Element::boxed(BoxStyle::filled(Color::rgb(9, 9, 9)));
            if rng.one_in(2) {
                el = el.width(rng.pick(&[8.0, 40.0, 130.0]));
            }
            if rng.one_in(2) {
                el = el.height(rng.pick(&[8.0, 24.0, 90.0]));
            }
            el
        }
        1 => Element::boxed(BoxStyle::filled(Color::rgb(9, 9, 9)))
            .aspect_ratio(rng.pick(&[1.0, 1.5, 0.5])),
        _ => text(rng),
    }
}

/// A random tree `depth` containers deep at the most: rows and columns
/// (wrapping, scrolling, growing and shrinking children), grids of every
/// kind of track, layers, and text flowing around boxes.
fn tree(rng: &mut Rng, depth: u32) -> Element {
    if depth == 0 || rng.one_in(4) {
        let el = leaf(rng);
        return decorate(rng, el);
    }
    let n = 1 + rng.below(4) as usize;
    let children = |rng: &mut Rng| (0..n).map(|_| tree(rng, depth - 1)).collect::<Vec<_>>();
    let el = match rng.below(8) {
        0..=3 => {
            let axis = rng.pick(&[Axis::Horizontal, Axis::Vertical]);
            let mut el = Element::stack(axis, children(rng)).gap(rng.pick(&[0.0, 4.0, 12.0]));
            if rng.one_in(4) {
                el = el.wrap();
            }
            if rng.one_in(6) {
                el = el.scrollable(ScrollId(rng.below(1000) as u32));
            }
            el.align(
                rng.pick(&[Align::Start, Align::Center, Align::End]),
                rng.pick(&[Align::Start, Align::Center, Align::Stretch]),
            )
        }
        4 | 5 => {
            let tracks = (0..1 + rng.below(3))
                .map(|_| {
                    rng.pick(&[
                        Track::Auto,
                        Track::Fr(1.0),
                        Track::Fr(2.0),
                        Track::Fixed(70.0),
                    ])
                })
                .collect();
            let cells = children(rng)
                .into_iter()
                .map(|c| if rng.one_in(5) { c.span(2, 1) } else { c })
                .collect();
            Element::grid(tracks, cells)
                .column_gap(rng.pick(&[0.0, 6.0]))
                .row_gap(rng.pick(&[0.0, 6.0]))
        }
        6 => Element::layers(children(rng)),
        _ => {
            let mut el =
                Element::flow_text(Element::text(WORDS[2].repeat(3), 14.0, Color::rgb(0, 0, 0)));
            for (k, child) in children(rng).into_iter().enumerate() {
                let item = match k % 3 {
                    0 => FlowItem::float_left(),
                    1 => FlowItem::float_right(),
                    _ => FlowItem::at(Point::new(30.0, 20.0)),
                };
                el = el.flow_child(item, child);
            }
            el
        }
    };
    decorate(rng, el)
}

/// Sizes, bounds and flex factors, on some elements.
fn decorate(rng: &mut Rng, mut el: Element) -> Element {
    if rng.one_in(3) {
        el = el.padding(Insets::uniform(rng.pick(&[2.0, 8.0])));
    }
    if rng.one_in(4) {
        el = el.grow(1.0);
    }
    if rng.one_in(4) {
        el = el.shrink(1.0);
    }
    if rng.one_in(8) {
        el = el.width(rng.pick(&[60.0, 200.0]));
    }
    if rng.one_in(8) {
        el = el.max_width(rng.pick(&[50.0, 260.0]));
    }
    if rng.one_in(8) {
        el = el.min_width(rng.pick(&[30.0, 120.0]));
    }
    if rng.one_in(10) {
        el = el.min_height(40.0);
    }
    if rng.one_in(10) {
        el = el.align_self(rng.pick(&[Align::Start, Align::Center, Align::End]));
    }
    el
}

/// Every node's box and text overflow, in order.
fn boxes(node: &LayoutNode, out: &mut Vec<[u64; 4]>) {
    let b = node.bounds;
    out.push([
        b.min_x().to_bits(),
        b.min_y().to_bits(),
        b.width().to_bits(),
        b.height().to_bits(),
    ]);
    out.push([
        node.scroll_tail.0.to_bits(),
        node.scroll_tail.1.to_bits(),
        node.children.len() as u64,
        0,
    ]);
    for child in &node.children {
        boxes(child, out);
    }
}

fn bits(s: Size) -> [u64; 2] {
    [s.width.to_bits(), s.height.to_bits()]
}

#[test]
fn trees_lay_out_the_same_with_and_without_what_measuring_keeps() {
    let system = Font::system_default();
    let mut rng = Rng(0x5717_991E);
    let mut kept_any = 0;
    for k in 0..60 {
        let el = tree(&mut rng, 4);
        // With a font and with none (text then measures nothing).
        let font = if k % 3 == 0 { None } else { system.as_ref() };
        for (w, h) in [(640.0, 480.0), (180.0, 900.0), (0.0, 0.0), (1e4, 30.0)] {
            let bounds = Rect::from_xywh(3.0, 5.0, w, h);
            let (mut with, mut without) = (Vec::new(), Vec::new());
            boxes(&layout(&el, bounds, font), &mut with);
            without_kept(|| boxes(&layout(&el, bounds, font), &mut without));
            assert_eq!(with, without, "tree {k} laid out in {w}x{h}");
            for avail in [
                Size::new(w, h),
                Size::new(w, f64::INFINITY),
                Size::new(f64::INFINITY, f64::INFINITY),
            ] {
                assert_eq!(
                    bits(measure(&el, avail, font)),
                    bits(without_kept(|| measure(&el, avail, font))),
                    "tree {k} measured in {avail:?}"
                );
            }
            let limits = |(a, b): (Size, Size)| [bits(a), bits(b)];
            assert_eq!(
                limits(content_limits(&el, w, font)),
                limits(without_kept(|| content_limits(&el, w, font))),
                "tree {k}'s limits {w} wide"
            );
        }
        assert_eq!(
            bits(natural_size(&el, font)),
            bits(without_kept(|| natural_size(&el, font))),
            "tree {k}'s natural size"
        );
        // The trees do get measured more than once in the same space.
        let pass = super::Pass::enter();
        let number = super::Pass::number(font);
        let room = Size::new(640.0, 480.0);
        measure(&el, room, font);
        kept_any += usize::from(el.measured.get(number, room).is_some());
        drop(pass);
    }
    assert!(kept_any > 40, "{kept_any}");
}

#[test]
fn what_measuring_keeps_lasts_one_pass() {
    let room = Size::new(300.0, 300.0);
    let el = Element::boxed(BoxStyle::default()).width(10.0).height(10.0);
    let col = Element::stack(Axis::Vertical, vec![el.clone(), el]);
    assert_eq!(measure(&col, room, None), Size::new(10.0, 20.0));
    // Changed since: measured again, down to its children.
    let ElementKind::Stack { mut children, .. } = col.kind.clone() else {
        unreachable!()
    };
    children[1] = children[1].clone().width(30.0);
    let mut wider = col;
    wider.kind = ElementKind::Stack {
        axis: Axis::Vertical,
        gap: 0.0,
        main_align: Align::Start,
        cross_align: Align::Stretch,
        children,
    };
    assert_eq!(measure(&wider, room, None), Size::new(30.0, 20.0));
    // In place, between two passes.
    if let ElementKind::Stack { children, .. } = &mut wider.kind {
        children[0].layout.size.height = Some(50.0);
    }
    assert_eq!(measure(&wider, room, None), Size::new(30.0, 60.0));
}

#[test]
fn a_copy_of_a_measured_element_measures_for_itself() {
    let room = Size::new(300.0, 300.0);
    let el = Element::boxed(BoxStyle::default()).width(10.0).height(10.0);
    let _pass = super::Pass::enter();
    let number = super::Pass::number(None);
    assert_eq!(measure(&el, room, None), Size::new(10.0, 10.0));
    assert_eq!(el.measured.get(number, room), Some(Size::new(10.0, 10.0)));
    // Another space, or another pass: nothing kept.
    assert_eq!(el.measured.get(number, Size::new(300.0, 301.0)), None);
    assert_eq!(el.measured.get(number + 1, room), None);
    // A copy has nothing kept, and is the same element all the same.
    let copy = el.clone();
    assert_eq!(copy.measured.get(number, room), None);
    assert_eq!(copy, el);
    let taller = copy.height(40.0);
    assert_eq!(measure(&taller, room, None), Size::new(10.0, 40.0));
}

#[test]
fn only_unconstrained_labels_reuse_their_size_for_overflow() {
    use crate::core::render::measured_label;

    let font = Font::system_default();
    let font = font.as_ref();
    let room = Size::new(240.0, 100.0);
    let narrow = Size::new(24.0, 10.0);
    let label = Element::text("Wide label\nSecond line", 16.0, Color::BLACK);
    let natural = Size::new(80.0, 35.0);
    // Seed a pass directly. A system fallback loaded on another test
    // thread can invalidate a live pass at any time.
    label.measured.set(1, room, natural);
    assert_eq!(measured_label(&label, 1), Some(natural));
    assert_eq!(measured_label(&label, 2), None);
    for size in [Size::new(0.0, 10.0), Size::new(10.0, 0.0)] {
        label.measured.set(1, room, size);
        assert_eq!(measured_label(&label, 1), None);
    }
    let _pass = super::Pass::enter();
    for changed in [
        label.clone().wrap(),
        label.clone().max_lines(1),
        label.clone().ellipsis(Ellipsis::End),
        label.clone().width(42.0),
        label.clone().min_height(100.0),
        label.clone().max_width(80.0),
        label.clone().padding(Insets::uniform(2.0)),
        label.clone().aspect_ratio(2.0),
    ] {
        let seeded = changed.clone();
        seeded.measured.set(1, room, natural);
        assert_eq!(measured_label(&seeded, 1), None);
        measure(&changed, room, font);
        assert_eq!(
            measure(&changed, narrow, font),
            without_kept(|| measure(&changed, narrow, font))
        );
    }
}

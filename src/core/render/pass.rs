//! A pass over an element tree, within which an element measured in some
//! space once isn't measured again.

use crate::render::Font;

/// One pass over an element tree: a call of [`measure`](super::measure),
/// [`layout`](super::layout) or [`content_limits`](super::content_limits)
/// from outside them, and all they call. Within it the
/// tree is borrowed, so an element measures the same in the same space
/// every time, and `measure` keeps what it found on the element (see
/// [`Measured`](crate::core::element::Measured)).
///
/// A pass has a number no other has. It takes a new one when what text
/// measures with changes under it: a font's chain growing (a system
/// fallback loaded for a character measured just now), or another font
/// handed down.
pub(super) struct Pass;

#[derive(Clone, Copy)]
struct PassState {
    /// How many calls deep in the pass; none outside one.
    depth: u32,
    number: u64,
    /// [`chains_grown`](crate::render::font::chains_grown) when the number
    /// was taken.
    grown: u64,
    /// The font the pass measures with (only ever compared).
    font: *const Font,
}

thread_local! {
    static PASS: std::cell::Cell<PassState> = const {
        std::cell::Cell::new(PassState {
            depth: 0,
            number: 0,
            grown: 0,
            font: std::ptr::null(),
        })
    };
}

/// Numbers passes on every thread (an element measured on one thread and
/// then on another must not find its own pass's number there).
static NEXT_PASS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Pass {
    /// Start a pass, or go one call deeper into the one under way; it ends
    /// when the outermost of these is dropped.
    #[inline]
    pub(super) fn enter() -> Pass {
        PASS.with(|p| {
            let mut s = p.get();
            if s.depth == 0 {
                // Nothing kept by an earlier pass counts.
                s.grown = u64::MAX;
            }
            s.depth += 1;
            p.set(s);
        });
        Pass
    }

    /// The number of the pass under way, measuring with `font`.
    #[inline]
    pub(super) fn number(font: Option<&Font>) -> u64 {
        let font = font.map_or(std::ptr::null(), std::ptr::from_ref);
        let grown = crate::render::font::chains_grown();
        PASS.with(|p| {
            let mut s = p.get();
            if s.grown != grown || !std::ptr::eq(s.font, font) {
                s.number = NEXT_PASS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                s.grown = grown;
                s.font = font;
                p.set(s);
            }
            s.number
        })
    }
}

impl Pass {
    /// Whether `measure` uses what it kept: always, but in a test comparing
    /// layouts with and without (see [`without_kept`]).
    #[inline]
    pub(super) fn keeps() -> bool {
        #[cfg(test)]
        let keeps = !OFF.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let keeps = true;
        keeps
    }
}

#[cfg(test)]
thread_local! {
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `f`, with every element measured afresh each time.
#[cfg(test)]
pub(crate) fn without_kept<R>(f: impl FnOnce() -> R) -> R {
    let was = OFF.with(|o| o.replace(true));
    let out = f();
    OFF.with(|o| o.set(was));
    out
}

/// A size `kept` on an element must be what measuring it again gives
/// (`fresh`), unless what text measures with changed while it was measured
/// again (the pass is no longer `pass`).
#[cfg(test)]
pub(super) fn check_kept(
    kept: crate::geometry::Size,
    fresh: crate::geometry::Size,
    font: Option<&Font>,
    pass: u64,
) {
    if Pass::number(font) != pass {
        return;
    }
    let same = |a: f64, b: f64| a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan());
    assert!(
        same(kept.width, fresh.width) && same(kept.height, fresh.height),
        "an element measured {kept:?} earlier in this pass measures {fresh:?} now"
    );
}

impl Drop for Pass {
    #[inline]
    fn drop(&mut self) {
        PASS.with(|p| {
            let mut s = p.get();
            s.depth -= 1;
            p.set(s);
        });
    }
}

#[cfg(test)]
#[path = "pass_tests.rs"]
mod tests;

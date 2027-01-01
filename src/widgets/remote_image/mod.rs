//! Pictures whose bytes come later: [`remote_image`] shows what an
//! [`ImageLoader`] has for a key (a thumbnail's URL, say), with a
//! placeholder while it loads, a short fade-in when it arrives and an error
//! look when it can't be had.

mod decode;
mod loader;
#[cfg(test)]
mod tests;

pub use loader::{ImageLoader, ImageRequest, ImageState, LoaderStats};
pub(crate) use loader::{MemoImage, build_done, window_closed};

use std::sync::{Arc, OnceLock};

use crate::anim::Easing;
use crate::core::{Align, BoxStyle, Cx, Element};
use crate::render::{Color, ImageFit, ImageSource, Pixmap, Svg};
use crate::style::Theme;
use decode::Want;
use loader::{Look, Showing};

/// The picture `loader` has for `key`, sized and placed like an
/// [`image`](crate::widgets::image): a placeholder while its bytes are on
/// their way (the theme's by default), the picture fading in when they
/// arrive, an error look if they can't be had. Finish it with
/// [`view`](RemoteImage::view):
///
/// ```
/// use stipple::prelude::*;
///
/// struct Feed {
///     thumbs: ImageLoader,
/// }
///
/// fn card(s: &Feed, cx: &mut Cx<Feed>, url: &str) -> Element {
///     remote_image(&s.thumbs, url)
///         .fit(ImageFit::Cover)
///         .width(320.0)
///         .height(180.0)
///         .radius(10.0)
///         .view(cx)
/// }
/// # let feed = Feed { thumbs: ImageLoader::new(|_: &str| Err::<Vec<u8>, _>("offline")) };
/// # let theme = Theme::light();
/// # let _ = card(&feed, &mut Cx::new(&theme), "https://example.com/a.jpg");
/// ```
///
/// Give it its size here rather than on the element `view` returns: the
/// picture is decoded at that size (at the window's scale), not at its
/// file's. Everything else (a key, a tap, padding) goes on the element.
pub fn remote_image<'a>(loader: &'a ImageLoader, key: &'a str) -> RemoteImage<'a> {
    RemoteImage {
        loader,
        key,
        fit: ImageFit::default(),
        width: None,
        height: None,
        radius: 0.0,
        placeholder: Placeholder::default(),
        error: None,
        retry_on_tap: false,
    }
}

/// A picture an [`ImageLoader`] loads, as [`remote_image`] starts it:
/// its fit, size, corners and looks while it isn't there, finished with
/// [`view`](Self::view).
#[derive(Clone, Debug)]
#[must_use = "a remote image shows once `view` makes it an element"]
pub struct RemoteImage<'a> {
    loader: &'a ImageLoader,
    key: &'a str,
    fit: ImageFit,
    width: Option<f64>,
    height: Option<f64>,
    radius: f64,
    placeholder: Placeholder,
    error: Option<Placeholder>,
    retry_on_tap: bool,
}

impl<'a> RemoteImage<'a> {
    /// How the picture is placed in its box ([`ImageFit::Contain`] by
    /// default), as [`Element::fit`] places an image's.
    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }

    /// Its width, in logical pixels; with no height, the height follows the
    /// picture's aspect ratio once it's there (until then the placeholder
    /// has none: give the element [`Element::aspect_ratio`] if the
    /// pictures' is known). The picture is decoded no wider than it's
    /// shown.
    pub fn width(mut self, width: f64) -> Self {
        self.width = Some(width);
        self
    }

    /// Its height, in logical pixels (see [`width`](Self::width)).
    pub fn height(mut self, height: f64) -> Self {
        self.height = Some(height);
        self
    }

    /// Round its corners, the placeholder's and the picture's alike
    /// (half the side of a square is a round avatar).
    pub fn radius(mut self, radius: f64) -> Self {
        self.radius = radius;
        self
    }

    /// What shows while the picture loads: a color, a picture of the app's
    /// (a generic one, a tiny blurred preview), an element (a spinner, an
    /// icon; centered if it's sized, else filling the box), or
    /// [`Placeholder::none`]. The theme's faint fill by default.
    pub fn placeholder(mut self, placeholder: impl Into<Placeholder>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// What shows if the picture can't be had: by default the placeholder
    /// with a broken-picture mark over it.
    pub fn error(mut self, error: impl Into<Placeholder>) -> Self {
        self.error = Some(error.into());
        self
    }

    /// A tap on the error look loads the picture again
    /// ([`ImageLoader::retry`]). Off by default, so a card the picture is
    /// in keeps its own taps.
    pub fn retry_on_tap(mut self) -> Self {
        self.retry_on_tap = true;
        self
    }

    fn attach<S: 'static>(&self, cx: &Cx<S>) -> &Arc<loader::Shared> {
        let shared = self.loader.shared();
        shared.attach(|| {
            let handle = cx.handle();
            Arc::new(move |job: Box<dyn FnOnce() + Send>| {
                handle.update(move |_: &mut S| job());
            })
        });
        shared
    }

    /// Load this picture ahead of showing it, at the same size and scale
    /// as [`view`](Self::view). Returns whether a load was queued.
    ///
    /// Prefetch a few upcoming thumbnails. Visible pictures go first,
    /// repeated requests share one load, and the prefetched picture counts
    /// against the normal cache budget. A completed prefetch shows at once
    /// without a placeholder or fade. Use [`ImageLoader::remove`] to
    /// abandon one, or [`ImageLoader::trim`] to drop all unused pictures.
    pub fn prefetch<S: 'static>(self, cx: &Cx<S>) -> bool {
        let want = Want::new(self.width, self.height, cx.scale_hint(), self.fit);
        self.attach(cx).prefetch(self.key, want)
    }

    /// The element for this build: the picture once it's there, the
    /// placeholder until then (queuing its load if it's new), or the error
    /// look. While the picture fades in, the view asks for frames.
    pub fn view<S: 'static>(self, cx: &mut Cx<S>) -> Element {
        let shared = self.attach(cx);
        let at = Showing {
            window: cx.window_id(),
            build: cx.build_id(),
            want: Want::new(self.width, self.height, cx.scale_hint(), self.fit),
            now: cx.frame_time(),
        };
        let look = shared.show(self.key, &at);
        // A placeholder, failure or fade can change on the next build
        // with identical app state. A stable picture can be reused.
        cx.observe_image(|| match &look {
            Look::Shown(pixels) => Some(MemoImage::new(shared, self.key, pixels, cx.scale_hint())),
            _ => None,
        });
        let theme = *cx.theme();
        let frame = Frame {
            width: self.width,
            height: self.height,
            radius: self.radius,
        };
        let fit = self.fit;
        match look {
            Look::Shown(pixmap) => frame.apply(Element::image(pixmap).fit(fit)),
            Look::Waiting => frame.apply(self.placeholder.element(&theme, fit)),
            Look::Fading(pixmap, t) => {
                cx.request_frame();
                let opacity = Easing::EaseOut.apply(t) as f32;
                let picture = Element::image(pixmap).fit(fit).opacity(opacity);
                let children = self
                    .placeholder
                    .backdrop(&theme, fit)
                    .into_iter()
                    .chain([picture])
                    .collect();
                frame.apply(layers(children))
            }
            Look::Failed => {
                let el = match self.error {
                    Some(error) => error.element(&theme, fit),
                    None => {
                        let mark = broken_mark()
                            .map(|svg| Element::image(svg).width(20.0).height(20.0).opacity(0.7));
                        let children = self
                            .placeholder
                            .backdrop(&theme, fit)
                            .into_iter()
                            .chain(mark)
                            .collect();
                        layers(children)
                    }
                };
                let el = frame.apply(el);
                if self.retry_on_tap {
                    let loader = self.loader.clone();
                    let key = self.key.to_owned();
                    el.on_tap(cx, move |_: &mut S| {
                        loader.retry(&key);
                    })
                } else {
                    el
                }
            }
        }
    }
}

/// What shows in a [`remote_image`]'s box while its picture isn't there
/// ([`RemoteImage::placeholder`]) or can't be had
/// ([`RemoteImage::error`]): from a [`Color`], a picture (an
/// `Arc<Pixmap>`, an `Arc<Svg>`, an [`ImageSource`]), an [`Element`], or
/// nothing ([`Placeholder::none`]).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Placeholder(Fill);

#[derive(Clone, Debug, PartialEq, Default)]
enum Fill {
    /// A faint fill of the theme's text color.
    #[default]
    Theme,
    Nothing,
    Color(Color),
    Picture(ImageSource),
    Element(Box<Element>),
}

impl Placeholder {
    /// Nothing: what's behind the box shows, or its own fill if the app
    /// gives the element one ([`Element::fill`] on what
    /// [`view`](RemoteImage::view) returns).
    pub fn none() -> Self {
        Placeholder(Fill::Nothing)
    }

    /// The element showing it, filling the box.
    fn element(self, theme: &Theme, fit: ImageFit) -> Element {
        match self.0 {
            Fill::Element(el) => layers(vec![*el]),
            fill => Placeholder(fill)
                .backdrop(theme, fit)
                .unwrap_or_else(|| Element::boxed(BoxStyle::default())),
        }
    }

    /// What a fading picture (or the error mark) is drawn over.
    fn backdrop(self, theme: &Theme, fit: ImageFit) -> Option<Element> {
        Some(match self.0 {
            Fill::Theme => Element::boxed(BoxStyle::filled(theme.palette.text.with_alpha(24))),
            Fill::Nothing => return None,
            Fill::Color(color) => Element::boxed(BoxStyle::filled(color)),
            Fill::Picture(source) => Element::image(source).fit(fit),
            Fill::Element(el) => *el,
        })
    }
}

impl From<Color> for Placeholder {
    fn from(color: Color) -> Self {
        Placeholder(Fill::Color(color))
    }
}

impl From<Element> for Placeholder {
    fn from(el: Element) -> Self {
        Placeholder(Fill::Element(Box::new(el)))
    }
}

impl From<ImageSource> for Placeholder {
    fn from(source: ImageSource) -> Self {
        Placeholder(Fill::Picture(source))
    }
}

impl From<Arc<Pixmap>> for Placeholder {
    fn from(pixmap: Arc<Pixmap>) -> Self {
        Placeholder(Fill::Picture(pixmap.into()))
    }
}

impl From<&Arc<Pixmap>> for Placeholder {
    fn from(pixmap: &Arc<Pixmap>) -> Self {
        Placeholder(Fill::Picture(pixmap.into()))
    }
}

impl From<Arc<Svg>> for Placeholder {
    fn from(svg: Arc<Svg>) -> Self {
        Placeholder(Fill::Picture(svg.into()))
    }
}

impl From<&Arc<Svg>> for Placeholder {
    fn from(svg: &Arc<Svg>) -> Self {
        Placeholder(Fill::Picture(svg.into()))
    }
}

/// The box a [`RemoteImage`] is in, whatever shows in it.
#[derive(Clone, Copy, Debug)]
struct Frame {
    width: Option<f64>,
    height: Option<f64>,
    radius: f64,
}

impl Frame {
    fn apply(self, mut el: Element) -> Element {
        if let Some(width) = self.width {
            el = el.width(width);
        }
        if let Some(height) = self.height {
            el = el.height(height);
        }
        if self.radius > 0.0 {
            el = el.radius(self.radius);
        }
        el
    }
}

/// `children` over one another, those without a size filling the box and
/// the others centered in it, clipped to the box (and so to its rounded
/// corners). (A layers element centers a child at its measured size, which
/// for a fill with no content is nothing, so only the sized ones go in a
/// centering layer of their own, which fills the box.)
fn layers(children: Vec<Element>) -> Element {
    let children = children
        .into_iter()
        .map(|c| {
            let size = c.layout.size;
            if size.width.is_some() || size.height.is_some() {
                Element::layers(vec![c]).align(Align::Center, Align::Center)
            } else {
                c
            }
        })
        .collect();
    Element::layers(children).clip()
}

/// The mark over a picture that can't be had: a framed landscape, struck
/// through. Gray, to read on light and dark themes alike.
fn broken_mark() -> Option<Arc<Svg>> {
    static MARK: OnceLock<Option<Arc<Svg>>> = OnceLock::new();
    MARK.get_or_init(|| {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><g fill="none" stroke="#8c8c8c" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 17l5-5 4 4 2.5-2.5L21 20"/><circle cx="15.5" cy="8.5" r="1.5"/><path d="M2 22L22 2"/></g></svg>"##;
        Svg::parse(svg).ok().map(Arc::new)
    })
    .clone()
}

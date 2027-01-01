//! [`web_app!`]: the exports a browser page calls.

/// Make this crate a web app: generate the C ABI that `web/stipple.js` (in
/// Stipple's repository) calls to run `$make`'s [`App`](crate::App) in a
/// `<canvas>`.
///
/// `$make` is a function (or closure) that returns the app, or that runs it
/// itself and returns nothing, such as a program's `main`: on the web,
/// [`App::run`](crate::App::run) hands the app to the page and returns, so
/// `stipple::web_app!(main)` makes a native program's `main` the web app as it
/// is. The app fills the canvas, whatever
/// [`logical_size`](crate::App::logical_size) it asked for. Call the macro
/// once, at the top level of a `cdylib` crate built for
/// `wasm32-unknown-unknown`; on other targets it expands to nothing, so the
/// crate still builds and tests natively.
///
/// ```
/// use stipple::prelude::*;
///
/// fn app() -> App<()> {
///     App::new((), |_, cx| label(cx, "Hello, web!")).theme(Theme::dark())
/// }
///
/// stipple::web_app!(app);
/// ```
///
/// The page loads the module with `stipple.js`:
///
/// ```js
/// import { start } from "./stipple.js";
/// await start(document.getElementById("app"), "myapp.wasm", { font: "font.ttf" });
/// ```
///
/// To keep the program a binary too, give the crate a library target whose
/// root includes `main.rs` as a module, and call the macro at the bottom of
/// `main.rs` (see `docs/platforms/web.md`).
///
/// The exports, all prefixed `stipple_`, are an implementation detail shared
/// with `stipple.js`; see `docs/platforms/web.md`.
#[macro_export]
macro_rules! web_app {
    ($make:expr) => {
        #[cfg(target_arch = "wasm32")]
        #[doc(hidden)]
        pub mod __stipple_web_exports {
            #[allow(unused_imports)]
            use super::*;
            use $crate::platform::backend::web as glue;

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_alloc(len: usize) -> *mut u8 {
                glue::alloc(len)
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_set_font(ptr: *mut u8, len: usize) {
                glue::set_font(unsafe { glue::take_bytes(ptr, len) });
            }

            // `$make` may be the binary's own `main` (when the crate's binary
            // is built for wasm32 too), which isn't recursion here.
            #[allow(clippy::main_recursion)]
            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_start(width: f64, height: f64, scale: f64) {
                glue::start(width, height, scale, || ($make)());
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_resize(width: f64, height: f64, scale: f64) {
                glue::resize(width, height, scale);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_pointer(kind: u32, button: u32, x: f64, y: f64, mods: u32) {
                glue::pointer(kind, button, x, y, mods);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_touch(phase: u32, id: u32, x: f64, y: f64) {
                glue::touch(phase, id, x, y);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_wheel(dx: f64, dy: f64, mode: u32) {
                glue::wheel(dx, dy, mode);
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_key(ptr: *mut u8, len: usize, mods: u32) -> u32 {
                let key = unsafe { glue::take_string(ptr, len) };
                u32::from(glue::key(&key, mods))
            }

            /// # Safety
            /// Each pointer/length pair comes from one `stipple_alloc`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_key_raw(
                key: *mut u8,
                key_len: usize,
                code: *mut u8,
                code_len: usize,
                mods: u32,
                flags: u32,
            ) -> u32 {
                let key = unsafe { glue::take_string(key, key_len) };
                let code = unsafe { glue::take_string(code, code_len) };
                u32::from(glue::key_raw(&key, &code, mods, flags))
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_paste(ptr: *mut u8, len: usize) {
                glue::paste(unsafe { glue::take_string(ptr, len) });
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_paste_html(ptr: *mut u8, len: usize) {
                glue::paste_html(unsafe { glue::take_string(ptr, len) });
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_ime(kind: u32, ptr: *mut u8, len: usize) {
                glue::ime(kind, unsafe { glue::take_string(ptr, len) });
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_color_scheme(dark: u32, accent: i32) {
                glue::color_scheme(dark != 0, accent);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_apple_host(apple: u32) {
                glue::apple_host(apple != 0);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_reduced_motion(reduced: u32) {
                glue::reduced_motion(reduced != 0);
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_locale(ptr: *mut u8, len: usize) {
                glue::locale(unsafe { glue::take_string(ptr, len) });
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_network(
                online: u32,
                transport: u32,
                metered: u32,
                constrained: u32,
                network: u32,
            ) {
                glue::network(online, transport, metered, constrained, network);
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_renderer(ptr: *mut u8, len: usize) {
                glue::renderer(unsafe { glue::take_string(ptr, len) });
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_media_command(kind: u32, seconds: f64) {
                glue::media_command(kind, seconds);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_visible(on: u32) {
                glue::visible(on != 0);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_gpu_hardware(on: u32) {
                glue::gpu_hardware(on != 0);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_redraw() {
                glue::redraw();
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_safe_area(top: f64, right: f64, bottom: f64, left: f64) {
                glue::safe_area(top, right, bottom, left);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_keyboard_inset(inset: f64) {
                glue::keyboard_inset(inset);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_focus(focused: u32) {
                glue::focus(focused != 0);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_wake() {
                glue::on_wake();
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_frame() {
                glue::on_frame();
            }

            /// # Safety
            /// Each pointer/length pair comes from one `stipple_alloc`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_file(
                id: u32,
                name: *mut u8,
                name_len: usize,
                data: *mut u8,
                data_len: usize,
            ) {
                let name = unsafe { glue::take_string(name, name_len) };
                let data = unsafe { glue::take_bytes(data, data_len) };
                glue::file_picked(id, Some((name, data)));
            }

            /// # Safety
            /// Each pointer/length pair comes from one `stipple_alloc`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_asset(
                id: u32,
                path: *mut u8,
                path_len: usize,
                data: *mut u8,
                data_len: usize,
                status: u32,
            ) {
                let path = unsafe { glue::take_string(path, path_len) };
                let data = unsafe { glue::take_bytes(data, data_len) };
                glue::asset(id, path, data, status);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_file_cancel(id: u32) {
                glue::file_picked(id, None);
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_restore_state(ptr: *mut u8, len: usize) {
                glue::restore_state(unsafe { glue::take_bytes(ptr, len) });
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_save_state() {
                glue::save_state();
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_gamepad_connect(index: u32, ptr: *mut u8, len: usize) {
                glue::gamepad_connect(index, unsafe { glue::take_string(ptr, len) });
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_gamepad_disconnect(index: u32) {
                glue::gamepad_disconnect(index);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_gamepad_button(
                index: u32,
                button: u32,
                value: f64,
                pressed: u32,
            ) {
                glue::gamepad_button(index, button, value, pressed != 0);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_gamepad_axis(index: u32, axis: u32, value: f64) {
                glue::gamepad_axis(index, axis, value);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_answer(id: u32, value: u32) {
                glue::answer(id, value);
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_camera_frame(
                id: u32,
                ptr: *mut u8,
                len: usize,
                width: u32,
                height: u32,
                ms: f64,
            ) {
                glue::camera_frame(id, unsafe { glue::take_bytes(ptr, len) }, width, height, ms);
            }

            /// 1 if the frame was taken as the `<video>` itself (`source`,
            /// drawn by the GPU renderer), else 0: send its pixels.
            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_camera_video(
                id: u32,
                source: u32,
                width: u32,
                height: u32,
                ms: f64,
            ) -> u32 {
                u32::from(glue::camera_video(id, source, width, height, ms))
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_camera_caps(
                id: u32,
                flags: u32,
                zoom_min: f64,
                zoom_max: f64,
            ) {
                glue::camera_caps(id, flags, zoom_min, zoom_max);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_camera_failed(id: u32, code: u32) {
                glue::camera_failed(id, code);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_video_meta(id: u32, width: u32, height: u32, seconds: f64) {
                glue::video_meta(id, width, height, seconds);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_video_frame(
                id: u32,
                source: u32,
                width: u32,
                height: u32,
                seconds: f64,
                paused: u32,
            ) {
                glue::video_frame(id, source, width, height, seconds, paused != 0);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_video_ended(id: u32) {
                glue::video_ended(id);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_video_muted(id: u32, muted: u32) {
                glue::video_muted(id, muted != 0);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_video_failed(id: u32, code: u32) {
                glue::video_failed(id, code);
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn stipple_video_waiting(id: u32) {
                glue::video_waiting(id);
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_video_buffered(
                id: u32,
                track: u32,
                seconds: f64,
                ptr: *mut u8,
                len: usize,
            ) {
                glue::video_buffered(id, track, seconds, unsafe { glue::take_bytes(ptr, len) });
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_video_tracks(id: u32, ptr: *mut u8, len: usize) {
                glue::video_tracks(id, unsafe { glue::take_string(ptr, len) });
            }

            /// # Safety
            /// `ptr`/`len` come from one `stipple_alloc(len)`.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn stipple_notification(ptr: *mut u8, len: usize) {
                glue::notification_tapped(unsafe { glue::take_string(ptr, len) });
            }
        }

        // Natively there's nothing to export, but `$make` still counts as used.
        #[cfg(not(target_arch = "wasm32"))]
        const _: () = {
            let _ = $make;
        };
    };
}

/// What [`web_app!`]'s function returns: the app to run, or `()` when it ran
/// the app itself.
#[doc(hidden)]
pub trait WebEntry {
    /// Run the app, if it hasn't been.
    fn launch(self);
}

impl<S: 'static> WebEntry for crate::App<S> {
    fn launch(self) {
        self.run();
    }
}

impl WebEntry for () {
    fn launch(self) {}
}

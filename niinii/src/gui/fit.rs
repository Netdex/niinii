use std::ffi::CString;

use dear_imgui_rs::{sys, Ui};

/// The height a window needs for what it drew last frame.
#[derive(Clone, Copy, Debug)]
pub struct ContentHeight {
    /// At most the monitor's work area.
    pub height: f32,
    /// Whether the content fits in `height`. Dear ImGui decides on a
    /// scrollbar from last frame's size, so a window growing to fit would
    /// show one for a frame unless it is turned off while the content fits.
    pub fits: bool,
}

/// The height that fits the window titled `title` to what it drew last frame.
/// `None` until it has been drawn. Call before setting up that window's next
/// frame, as Dear ImGui applies the pending size constraints to the result.
pub fn content_height(_ui: &Ui, title: &str) -> Option<ContentHeight> {
    let title = CString::new(title).ok()?;
    // SAFETY: `_ui` proves a frame is in progress on the current context; the
    // window and its viewport stay valid until it ends.
    unsafe {
        let window = sys::igFindWindowByName(title.as_ptr());
        if window.is_null() || (*window).Viewport.is_null() {
            return None;
        }
        let height = sys::igCalcWindowNextAutoFitSize(window).y;
        let monitor = sys::igGetViewportPlatformMonitor((*window).Viewport.cast());
        let max = if monitor.is_null() {
            f32::MAX
        } else {
            (*monitor).WorkSize.y
        };
        Some(ContentHeight {
            height: height.min(max),
            fits: height <= max,
        })
    }
}

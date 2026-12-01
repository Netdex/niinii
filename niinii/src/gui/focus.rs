//! Clicking a niinii window takes the focus from the game. While niinii is kept
//! on top, the focus is given back as soon as niinii no longer wants input;
//! otherwise giving it back would raise the game over niinii's windows.

use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentProcessId,
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow},
};

/// Remembers the other application's window that last had the focus.
#[derive(Default)]
pub(super) struct ReturnFocus {
    window: Option<isize>,
}

impl ReturnFocus {
    /// Gives the focus back to that window if one of niinii's has it and
    /// `wants_input` is false and niinii is kept `on_top`. Returns whether the
    /// focus was given back.
    pub(super) fn update(&mut self, wants_input: bool, on_top: bool) -> bool {
        let (hwnd, ours) = foreground();
        if !ours {
            if !hwnd.is_null() {
                self.window = Some(hwnd as isize);
            }
        } else if let (Some(window), false, true) = (self.window, wants_input, on_top) {
            // SAFETY: a stale handle makes the call fail, nothing more.
            return unsafe { SetForegroundWindow(window as HWND) } != 0;
        }
        false
    }
}

/// The foreground window, and whether it is one of niinii's.
fn foreground() -> (HWND, bool) {
    // SAFETY: read-only queries on a window handle.
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (hwnd, pid == GetCurrentProcessId())
    }
}

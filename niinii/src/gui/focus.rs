//! Clicking a niinii window takes the focus from the game. It is given back as
//! soon as niinii no longer wants input.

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
    /// `wants_input` is false.
    pub(super) fn update(&mut self, wants_input: bool) {
        let (hwnd, ours) = foreground();
        if !ours {
            if !hwnd.is_null() {
                self.window = Some(hwnd as isize);
            }
        } else if let (Some(window), false) = (self.window, wants_input) {
            // SAFETY: a stale handle makes the call fail, nothing more.
            unsafe { SetForegroundWindow(window as HWND) };
        }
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

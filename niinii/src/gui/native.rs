use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use dear_imgui_rs::{sys, Id, NativeWindowInstanceId};
use dear_imgui_winit::WinitPlatform;
use windows_sys::Win32::Foundation::HWND;
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Window, WindowLevel},
};

use super::{Error, Frame};

/// Borderless-fullscreen games keep raising themselves above top-most
/// windows, so those are raised again this often.
const TOPMOST_REFRESH: Duration = Duration::from_millis(250);
/// Games raise themselves asynchronously once activated, so after niinii gives
/// the focus back its windows are raised every frame for this long.
const TOPMOST_BURST: Duration = Duration::from_millis(500);

/// Native window state the gui has applied on top of what the platform
/// backend manages.
#[derive(Clone, Copy, Default, PartialEq)]
struct Policy {
    /// Pointer input reaches other applications. ImGui's own `NoInputs`
    /// viewport flag only passes input to windows of the same thread.
    passthrough: bool,
    /// Raised to always-on-top. Lowered again only if raised here, so windows
    /// the backend makes top-most (tooltips, popups) are left alone.
    on_top: bool,
}

impl Policy {
    fn apply(self, applied: Policy, window: &Window) -> Result<(), Error> {
        if self.passthrough != applied.passthrough {
            window.set_cursor_hittest(!self.passthrough)?;
        }
        if self.on_top != applied.on_top {
            window.set_window_level(if self.on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            });
        }
        Ok(())
    }
}

pub(super) struct NativeWindows {
    applied: HashMap<NativeWindowInstanceId, Policy>,
    last_raise: Instant,
    burst_until: Instant,
}

impl Default for NativeWindows {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            applied: HashMap::new(),
            last_raise: now,
            burst_until: now,
        }
    }
}

impl NativeWindows {
    /// Raises top-most windows on every frame for a while, starting with this one.
    pub(super) fn raise_now(&mut self) {
        self.burst_until = Instant::now() + TOPMOST_BURST;
    }

    /// Brings every live secondary window in line with what `frame` declared.
    pub(super) fn reconcile(
        &mut self,
        platform: &WinitPlatform,
        frame: &Frame,
    ) -> Result<(), Error> {
        let raise = frame.on_top()
            && (self.last_raise.elapsed() >= TOPMOST_REFRESH || Instant::now() < self.burst_until);
        if raise {
            self.last_raise = Instant::now();
        }
        let mut live = HashMap::new();
        let mut raised = Vec::new();
        for snapshot in platform.window_snapshots()? {
            if snapshot.target.is_main {
                continue;
            }
            let instance = snapshot.target.instance_id;
            let want = Policy {
                passthrough: frame.passes_input_through(snapshot.target.viewport_id),
                on_top: frame.on_top(),
            };
            let applied = self.applied.get(&instance).copied().unwrap_or_default();
            if want != applied {
                platform
                    .with_window(instance, |window| want.apply(applied, window))?
                    .transpose()?;
            } else if raise && want.on_top {
                if let Some(hwnd) = platform.with_window(instance, hwnd)?.transpose()?.flatten() {
                    raised.push((focus_stamp(snapshot.target.viewport_id), hwnd));
                }
            }
            live.insert(instance, want);
        }
        self.applied = live;
        raise_topmost(raised)
    }
}

fn hwnd(window: &Window) -> Result<Option<HWND>, Error> {
    let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
        return Ok(None);
    };
    Ok(Some(handle.hwnd.get() as HWND))
}

/// When ImGui last saw the viewport created or focused. ImGui takes the
/// viewport with the highest stamp to be in front, also for hovering.
fn focus_stamp(viewport: Id) -> i32 {
    // SAFETY: the context is current; every ImGuiViewport is an ImGuiViewportP.
    unsafe {
        let viewport = sys::igFindViewportByID(viewport.raw()).cast::<sys::ImGuiViewportP>();
        viewport.as_ref().map_or(0, |v| v.LastFocusedStampCount)
    }
}

/// Moves `windows` to the top of the top-most windows without activating
/// them, in the order ImGui expects them stacked: the highest stamp in front.
/// winit skips this when a window is already marked always-on-top.
///
/// Owned windows (popups, tooltips) are left out: they stay above their owner
/// anyway, and raising one also raises its owner over niinii's other windows.
fn raise_topmost(mut windows: Vec<(i32, HWND)>) -> Result<(), Error> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindow, SetWindowPos, GW_OWNER, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    // SAFETY: queries on handles of live windows owned by this thread.
    windows.retain(|&(_, w)| unsafe { GetWindow(w, GW_OWNER) }.is_null());
    windows.sort_by_key(|&(stamp, _)| stamp);
    for (_, w) in windows {
        // SAFETY: `w` belongs to a live window of this thread.
        let ok = unsafe {
            SetWindowPos(
                w,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}

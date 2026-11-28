//! Snapping windows to the edges of their monitor's work area (the monitor,
//! less the taskbar).

use dear_imgui_rs::{sys, Ui};

/// Puts each edge within `distance` of the work area's matching edge onto it.
/// A dragged window moves there; any other resizable window grows or shrinks
/// there. Dear ImGui places a dragged window from the mouse each frame, so
/// dragging on past `distance` pulls it free again; a window being resized
/// follows the mouse until it is let go. Call after the frame begins, before
/// the windows are submitted.
pub(super) fn windows(_ui: &Ui, distance: f32) {
    // SAFETY: `_ui` proves a frame is in progress on the current context; its
    // windows and the monitor list stay valid until it ends.
    unsafe {
        let ctx = &*sys::igGetCurrentContext();
        let moving = ctx
            .MovingWindow
            .as_ref()
            .map(|window| window.RootWindowDockTree);
        let monitors = &ctx.PlatformIO.Monitors;
        let monitors = std::slice::from_raw_parts(monitors.Data, monitors.Size as usize);
        let windows = std::slice::from_raw_parts(ctx.Windows.Data, ctx.Windows.Size as usize);
        for &ptr in windows {
            let window = &mut *ptr;
            let dragged = moving == Some(ptr);
            let fixed = sys::ImGuiWindowFlags_ChildWindow
                | sys::ImGuiWindowFlags_Popup
                | sys::ImGuiWindowFlags_Tooltip
                | sys::ImGuiWindowFlags_AlwaysAutoResize
                | sys::ImGuiWindowFlags_NoResize;
            let resizable = window.Flags & fixed == 0 && !window.Collapsed;
            if !window.WasActive || !window.DockNode.is_null() || !(dragged || resizable) {
                continue;
            }
            // The monitor the mouse is on while dragging, else the window's.
            let at = if dragged {
                ctx.IO.MousePos
            } else {
                sys::ImVec2_c {
                    x: window.Pos.x + window.Size.x / 2.0,
                    y: window.Pos.y + window.Size.y / 2.0,
                }
            };
            let Some(monitor) = monitors.iter().find(|m| {
                let (pos, size) = (m.MainPos, m.MainSize);
                at.x >= pos.x && at.x < pos.x + size.x && at.y >= pos.y && at.y < pos.y + size.y
            }) else {
                continue;
            };
            let (work, area) = (monitor.WorkPos, monitor.WorkSize);
            let snap = if dragged { snap_move } else { snap_resize };
            let (x, width) = snap(window.Pos.x, window.Size.x, work.x, area.x, distance);
            let (y, height) = snap(window.Pos.y, window.Size.y, work.y, area.y, distance);
            let current = (window.Pos.x, window.Pos.y, window.Size.x, window.Size.y);
            if (x, y, width, height) != current {
                window.Pos = sys::ImVec2_c { x, y };
                window.Size = sys::ImVec2_c {
                    x: width,
                    y: height,
                };
                window.SizeFull = window.Size;
            }
        }
    }
}

/// On one axis: a span at `pos` of `len`, moved so a start or end within
/// `distance` of the area's lies on it.
fn snap_move(pos: f32, len: f32, start: f32, area: f32, distance: f32) -> (f32, f32) {
    let end = start + area;
    if (pos - start).abs() <= distance {
        (start, len)
    } else if (pos + len - end).abs() <= distance {
        (end - len, len)
    } else {
        (pos, len)
    }
}

/// On one axis: a span at `pos` of `len`, with a start or end within
/// `distance` of the area's moved onto it and the other kept.
fn snap_resize(pos: f32, len: f32, start: f32, area: f32, distance: f32) -> (f32, f32) {
    let end = start + area;
    let lo = if (pos - start).abs() <= distance {
        start
    } else {
        pos
    };
    let hi = if (pos + len - end).abs() <= distance {
        end
    } else {
        pos + len
    };
    (lo, hi - lo)
}

#[cfg(test)]
mod tests {
    use super::{snap_move, snap_resize};

    // A span in an area from 0 to 1000, snapping within 16.
    #[test]
    fn moving_snaps_to_the_near_edge() {
        assert_eq!(snap_move(10.0, 100.0, 0.0, 1000.0, 16.0), (0.0, 100.0));
        assert_eq!(snap_move(-10.0, 100.0, 0.0, 1000.0, 16.0), (0.0, 100.0));
        assert_eq!(snap_move(890.0, 100.0, 0.0, 1000.0, 16.0), (900.0, 100.0));
        assert_eq!(snap_move(500.0, 100.0, 0.0, 1000.0, 16.0), (500.0, 100.0));
    }

    #[test]
    fn resizing_snaps_each_edge_and_keeps_the_other() {
        assert_eq!(snap_resize(10.0, 100.0, 0.0, 1000.0, 16.0), (0.0, 110.0));
        assert_eq!(snap_resize(500.0, 490.0, 0.0, 1000.0, 16.0), (500.0, 500.0));
        assert_eq!(snap_resize(5.0, 990.0, 0.0, 1000.0, 16.0), (0.0, 1000.0));
        assert_eq!(snap_resize(500.0, 100.0, 0.0, 1000.0, 16.0), (500.0, 100.0));
    }
}

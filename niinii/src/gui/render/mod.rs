//! The GPU side of the gui: answering Dear ImGui's texture requests and drawing
//! every native window. Direct3D 12 through wgpu where a hardware adapter
//! supports it, otherwise Direct3D 11 (VMware guests have no Direct3D 12).
//! `NIINII_RENDERER=d3d11` forces Direct3D 11.

mod d3d11;
mod d3d12;

use std::sync::Arc;

use dear_imgui_rs::{Context, FrameToken};
use dear_imgui_winit::WinitPlatform;
use winit::{event_loop::ActiveEventLoop, window::Window};

use super::Error;

pub(super) trait Renderer {
    /// The GPU adapter rendering the windows: name, API and device type.
    fn adapter(&self) -> Arc<str>;

    /// Renders `frame`: answers its texture requests, has the platform create
    /// and move the native windows, then draws and presents each of them.
    fn render(
        &mut self,
        event_loop: &ActiveEventLoop,
        platform: &WinitPlatform,
        frame: FrameToken<'_>,
    ) -> Result<(), Error>;

    /// Releases what the renderer registered with `imgui`, before the platform
    /// destroys the native windows.
    fn shutdown(&mut self, imgui: &mut Context) -> Result<(), Error>;
}

/// Creates the renderer for `imgui`, after the platform has enabled viewports.
pub(super) fn create(
    host: &Arc<Window>,
    imgui: &mut Context,
    platform: &WinitPlatform,
) -> Result<Box<dyn Renderer>, Error> {
    let forced_d3d11 = std::env::var("NIINII_RENDERER").is_ok_and(|v| v == "d3d11");
    if !forced_d3d11 {
        if let Some(renderer) = d3d12::D3d12::new(host, imgui, platform)? {
            return Ok(Box::new(renderer));
        }
    }
    Ok(Box::new(d3d11::D3d11::new(imgui)?))
}

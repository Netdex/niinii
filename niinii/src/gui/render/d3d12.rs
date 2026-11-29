//! Direct3D 12 through wgpu.

use std::sync::Arc;

use dear_imgui_rs::{Context, FrameToken};
use dear_imgui_wgpu::{
    multi_viewport::{WgpuPreparedMainFrame, WinitViewportRoute},
    FramebufferExtent, GammaMode, WgpuInitInfo, WgpuRenderer, WgpuViewportSurfaceConfig,
};
use dear_imgui_winit::WinitPlatform;
use winit::{event_loop::ActiveEventLoop, window::Window};

use super::{Error, Renderer};

pub(super) struct D3d12 {
    host_surface: HostSurface,
    route: WinitViewportRoute,
    adapter: Arc<str>,
}

impl D3d12 {
    /// `None` without a hardware Direct3D 12 adapter that can present to
    /// `host`.
    pub(super) fn new(
        host: &Arc<Window>,
        imgui: &mut Context,
        platform: &WinitPlatform,
    ) -> Result<Option<Self>, Error> {
        // A DXGI swapchain made directly from an HWND cannot be transparent;
        // one made from a DirectComposition visual can.
        let mut instance_desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        instance_desc.backends = wgpu::Backends::DX12;
        instance_desc.backend_options.dx12.presentation_system =
            wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let instance = wgpu::Instance::new(instance_desc);
        let surface = instance.create_surface(Arc::clone(host))?;
        // Integrated GPUs first: niinii is light, and they are the ones
        // driving the display on most laptops.
        let Some(adapter) = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12))
            .into_iter()
            .filter(|adapter| {
                adapter.get_info().device_type != wgpu::DeviceType::Cpu
                    && adapter.is_surface_supported(&surface)
            })
            .min_by_key(|adapter| {
                adapter.get_info().device_type != wgpu::DeviceType::IntegratedGpu
            })
        else {
            return Ok(None);
        };
        let info = adapter.get_info();
        tracing::info!(adapter = ?info);
        let adapter_name: Arc<str> =
            format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type).into();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;

        let caps = surface.get_capabilities(&adapter);
        // Not sRGB: ImGui's colors and alpha are meant to blend in gamma space.
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|f| caps.formats.contains(f))
        .unwrap_or(caps.formats[0]);
        tracing::info!(?format, formats = ?caps.formats, alpha_modes = ?caps.alpha_modes, "surface");
        let size = host.inner_size();
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            // Only DirectComposition swapchains can be transparent.
            alpha_mode: if caps
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
            {
                wgpu::CompositeAlphaMode::PreMultiplied
            } else {
                caps.alpha_modes[0]
            },
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&device, &surface_config);

        let init = WgpuInitInfo::new(device.clone(), queue.clone(), format)
            .with_instance(instance)
            .with_adapter(adapter)
            .with_viewport_surface_config(WgpuViewportSurfaceConfig::from(&surface_config));
        let mut renderer = WgpuRenderer::new(init, imgui)?;
        renderer.set_gamma_mode(GammaMode::Auto);
        let route = WinitViewportRoute::attach(imgui, platform, renderer)
            .map_err(|failure| failure.into_parts().0)?;
        route.set_viewport_clear_color(wgpu::Color::TRANSPARENT)?;

        Ok(Some(Self {
            host_surface: HostSurface {
                surface,
                config: surface_config,
                device,
                queue,
            },
            route,
            adapter: adapter_name,
        }))
    }
}

impl Renderer for D3d12 {
    fn adapter(&self) -> Arc<str> {
        Arc::clone(&self.adapter)
    }

    fn render(
        &mut self,
        event_loop: &ActiveEventLoop,
        _platform: &WinitPlatform,
        frame: FrameToken<'_>,
    ) -> Result<(), Error> {
        let prepared = self.route.prepare(event_loop, frame)?;
        let main = self
            .route
            .complete_secondary(prepared, std::iter::empty())?;
        self.host_surface.present(&self.route, main)
    }

    fn shutdown(&mut self, imgui: &mut Context) -> Result<(), Error> {
        self.route.shutdown(imgui)?;
        Ok(())
    }
}

/// The hidden host window's surface. Nothing is drawn in its viewport, but
/// its frame still has to be recorded to complete the viewport transaction.
struct HostSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl HostSurface {
    fn present(
        &self,
        route: &WinitViewportRoute,
        main: WgpuPreparedMainFrame<'_>,
    ) -> Result<(), Error> {
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("host surface acquisition failed validation".into());
            }
        };
        let view = texture.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("host"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            route.record_main(
                main,
                &mut pass,
                FramebufferExtent::from_texture(&texture.texture),
            )?;
        }
        self.queue.submit(Some(encoder.finish()));
        self.queue.present(texture);
        Ok(())
    }
}

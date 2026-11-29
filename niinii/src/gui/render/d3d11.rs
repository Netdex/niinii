//! Direct3D 11. Each native window gets a DirectComposition swapchain, the
//! only kind that can be transparent.

use std::{collections::HashMap, mem, sync::Arc};

use dear_imgui_rs::{
    render::{
        DrawCmd, DrawCmdParams, DrawData, DrawIdx, DrawVert, ReconciledFrame, SnapshotTextureId,
        SynchronousRendererConsumer, TextureFeedback, TextureOp, TextureRequest,
    },
    sys, BackendFlags, Context, FrameToken, NativeWindowInstanceId, TextureFormat, TextureId,
};
use dear_imgui_winit::WinitPlatform;
use windows::{
    core::{s, Interface, PCSTR},
    Win32::{
        Foundation::{HMODULE, HWND, RECT},
        Graphics::{
            Direct3D::{
                Fxc::D3DCompile, ID3DBlob, D3D11_SRV_DIMENSION_TEXTURE2D, D3D_DRIVER_TYPE,
                D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
                D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            },
            Direct3D11::*,
            DirectComposition::{
                DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget,
                IDCompositionVisual,
            },
            Dxgi::{
                Common::{
                    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM,
                    DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
                },
                IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
                DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
        },
    },
};
use winit::{
    event_loop::ActiveEventLoop,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

use super::{Error, Renderer};

const VERTEX_SHADER: &str = r"
cbuffer vertexBuffer : register(b0) { float4x4 ProjectionMatrix; };
struct VS_INPUT { float2 pos : POSITION; float4 col : COLOR0; float2 uv : TEXCOORD0; };
struct PS_INPUT { float4 pos : SV_POSITION; float4 col : COLOR0; float2 uv : TEXCOORD0; };
PS_INPUT main(VS_INPUT input) {
    PS_INPUT output;
    output.pos = mul(ProjectionMatrix, float4(input.pos.xy, 0.f, 1.f));
    output.col = input.col;
    output.uv = input.uv;
    return output;
}";

const PIXEL_SHADER: &str = r"
struct PS_INPUT { float4 pos : SV_POSITION; float4 col : COLOR0; float2 uv : TEXCOORD0; };
sampler sampler0;
Texture2D texture0;
float4 main(PS_INPUT input) : SV_Target { return input.col * texture0.Sample(sampler0, input.uv); }";

pub(super) struct D3d11 {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    composition: IDCompositionDevice,
    pipeline: Pipeline,
    vertices: DynamicBuffer,
    indices: DynamicBuffer,
    textures: HashMap<SnapshotTextureId, Texture>,
    next_texture: u64,
    windows: HashMap<NativeWindowInstanceId, Target>,
    consumer: SynchronousRendererConsumer,
    adapter: Arc<str>,
}

impl D3d11 {
    /// Hardware first, then WARP.
    pub(super) fn new(imgui: &mut Context) -> Result<Self, Error> {
        let device = create_device(D3D_DRIVER_TYPE_HARDWARE, "Hardware")
            .or_else(|_| create_device(D3D_DRIVER_TYPE_WARP, "Warp"))?;
        Self::with_device(imgui, device)
    }

    fn with_device(
        imgui: &mut Context,
        (device, context, kind): (ID3D11Device, ID3D11DeviceContext, &str),
    ) -> Result<Self, Error> {
        // SAFETY: plain COM calls on the device just created.
        let (factory, composition, adapter) = unsafe {
            let dxgi: IDXGIDevice = device.cast()?;
            let adapter = dxgi.GetAdapter()?;
            let desc = adapter.GetDesc()?;
            let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(128);
            let name = String::from_utf16_lossy(&desc.Description[..len]);
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            (factory, composition, format!("{name} (Dx11, {kind})"))
        };
        tracing::info!(adapter, "Direct3D 11");
        let pipeline = Pipeline::new(&device)?;

        imgui.set_renderer_name(Some("niinii-d3d11".to_owned()))?;
        let io = imgui.io_mut();
        io.set_backend_flags(
            io.backend_flags()
                | BackendFlags::RENDERER_HAS_VTX_OFFSET
                | BackendFlags::RENDERER_HAS_TEXTURES
                | BackendFlags::RENDERER_HAS_VIEWPORTS,
        );
        let consumer = imgui.create_synchronous_renderer_consumer()?;

        Ok(Self {
            vertices: DynamicBuffer::new(D3D11_BIND_VERTEX_BUFFER),
            indices: DynamicBuffer::new(D3D11_BIND_INDEX_BUFFER),
            device,
            context,
            factory,
            composition,
            pipeline,
            textures: HashMap::new(),
            next_texture: 1,
            windows: HashMap::new(),
            consumer,
            adapter: adapter.into(),
        })
    }

    /// Renders `frame` and carries out its texture requests.
    fn reconcile<'frame>(
        &mut self,
        frame: FrameToken<'frame>,
    ) -> Result<ReconciledFrame<'frame>, Error> {
        let pending = frame.try_render(&self.consumer)?;
        let feedback = pending
            .texture_requests()
            .iter()
            .map(|request| self.apply(request))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(pending.reconcile_texture_feedback(feedback)?)
    }

    /// Carries out one texture request.
    fn apply(&mut self, request: &TextureRequest) -> Result<TextureFeedback, Error> {
        Ok(match request.operation() {
            TextureOp::Create {
                format,
                width,
                height,
                row_pitch,
                pixels,
            } => {
                let rgba = to_rgba(*format, *width, *height, *row_pitch, pixels);
                let texture =
                    Texture::new(&self.device, *width, *height, &rgba, self.next_texture)?;
                self.next_texture += 1;
                let id = texture.id;
                self.textures.insert(request.texture(), texture);
                request.uploaded(TextureId::new(id))?
            }
            TextureOp::Update { format, rects, .. } => {
                let Some(texture) = self.textures.get(&request.texture()) else {
                    return Ok(request.superseded());
                };
                for upload in rects {
                    let rect = upload.rect;
                    let (w, h) = (u32::from(rect.w), u32::from(rect.h));
                    let rgba = to_rgba(*format, w, h, upload.row_pitch, &upload.data);
                    let target = D3D11_BOX {
                        left: rect.x.into(),
                        top: rect.y.into(),
                        front: 0,
                        right: u32::from(rect.x) + w,
                        bottom: u32::from(rect.y) + h,
                        back: 1,
                    };
                    // SAFETY: `rgba` holds `h` rows of `w * 4` bytes, inside the box.
                    unsafe {
                        self.context.UpdateSubresource(
                            &texture.texture,
                            0,
                            Some(&target),
                            rgba.as_ptr().cast(),
                            w * 4,
                            0,
                        );
                    }
                }
                request.uploaded(TextureId::new(texture.id))?
            }
            TextureOp::Destroy => {
                self.textures.remove(&request.texture());
                request.destroyed()?
            }
        })
    }

    /// Draws and presents every visible secondary window. The main viewport's
    /// window is the hidden host and has nothing to show.
    fn draw_windows(&mut self, platform: &WinitPlatform) -> Result<(), Error> {
        let mut live = HashMap::new();
        // Only the first present waits for vertical blank, pacing the loop.
        // Waiting on each window would cost a refresh per window; the others
        // still show at the compositor's next frame, so they do not tear.
        let mut sync_interval = 1;
        for snapshot in platform.window_snapshots()? {
            if snapshot.target.is_main {
                continue;
            }
            // SAFETY: the frame was rendered and its windows updated; viewport
            // draw data stays valid until the next frame begins.
            let viewport = unsafe { sys::igFindViewportByID(snapshot.target.viewport_id.raw()) };
            let Some(viewport) = (unsafe { viewport.as_ref() }) else {
                continue;
            };
            let minimized = viewport.Flags & sys::ImGuiViewportFlags_IsMinimized != 0;
            let size = snapshot.physical_client_size;
            if viewport.DrawData.is_null() || minimized || size.width == 0 || size.height == 0 {
                continue;
            }
            let instance = snapshot.target.instance_id;
            let mut target = match self.windows.remove(&instance) {
                Some(target) => target,
                None => {
                    let hwnd = platform
                        .with_window(instance, hwnd)?
                        .ok_or("the window is gone")??;
                    Target::new(&self.device, &self.factory, &self.composition, hwnd)?
                }
            };
            target.resize(&self.device, &self.context, size.width, size.height)?;
            // SAFETY: `DrawData` is a transparent wrapper of `ImDrawData`.
            let draw_data = unsafe { &*viewport.DrawData.cast::<DrawData>() };
            if let Some(view) = &target.view {
                self.draw(view, target.size, draw_data)?;
            }
            // SAFETY: a plain present; occlusion is a success code.
            unsafe { target.swapchain.Present(sync_interval, DXGI_PRESENT(0)) }.ok()?;
            sync_interval = 0;
            live.insert(instance, target);
        }
        self.windows = live;
        Ok(())
    }

    /// Clears `view`, of `size` pixels, and draws `draw_data` into it.
    fn draw(
        &mut self,
        view: &ID3D11RenderTargetView,
        size: (u32, u32),
        draw_data: &DrawData,
    ) -> Result<(), Error> {
        let context = &self.context;
        // SAFETY: COM calls on live objects; the uploads below write within the
        // buffer sizes reserved for them.
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(view.clone())]), None);
            context.ClearRenderTargetView(view, &[0.0; 4]);
            if draw_data.total_vtx_count() == 0 {
                return Ok(());
            }
            let vertices = self.vertices.reserve(
                &self.device,
                draw_data.total_vtx_count() * mem::size_of::<DrawVert>(),
            )?;
            let indices = self.indices.reserve(
                &self.device,
                draw_data.total_idx_count() * mem::size_of::<DrawIdx>(),
            )?;
            upload(
                context,
                &vertices,
                draw_data.draw_lists().map(|l| l.vtx_buffer()),
            )?;
            upload(
                context,
                &indices,
                draw_data.draw_lists().map(|l| l.idx_buffer()),
            )?;
            self.pipeline
                .bind(context, draw_data, size, &vertices, &indices)?;

            let [x, y] = draw_data.display_pos();
            let [sx, sy] = draw_data.framebuffer_scale();
            let (width, height) = (size.0 as f32, size.1 as f32);
            let (mut vtx_base, mut idx_base) = (0, 0);
            for list in draw_data.draw_lists() {
                for command in list.commands() {
                    match command {
                        DrawCmd::Elements {
                            count,
                            cmd_params:
                                DrawCmdParams {
                                    clip_rect,
                                    texture_id,
                                    vtx_offset,
                                    idx_offset,
                                },
                        } => {
                            let left = ((clip_rect[0] - x) * sx).max(0.0);
                            let top = ((clip_rect[1] - y) * sy).max(0.0);
                            let right = ((clip_rect[2] - x) * sx).min(width);
                            let bottom = ((clip_rect[3] - y) * sy).min(height);
                            if right <= left || bottom <= top {
                                continue;
                            }
                            context.RSSetScissorRects(Some(&[RECT {
                                left: left as i32,
                                top: top as i32,
                                right: right as i32,
                                bottom: bottom as i32,
                            }]));
                            let view = self
                                .textures
                                .values()
                                .find(|t| t.id == texture_id.id())
                                .map(|t| t.view.clone());
                            context.PSSetShaderResources(0, Some(&[view]));
                            context.DrawIndexed(
                                count as u32,
                                (idx_base + idx_offset) as u32,
                                (vtx_base + vtx_offset) as i32,
                            );
                        }
                        DrawCmd::ResetRenderState => {
                            self.pipeline
                                .bind(context, draw_data, size, &vertices, &indices)?;
                        }
                        DrawCmd::SetSamplerNearest => {
                            context.PSSetSamplers(0, Some(&[Some(self.pipeline.nearest.clone())]));
                        }
                        DrawCmd::SetSamplerLinear | DrawCmd::SetSamplerFromTexture => {
                            context.PSSetSamplers(0, Some(&[Some(self.pipeline.linear.clone())]));
                        }
                        DrawCmd::RawCallback(_) => {
                            return Err("draw callbacks are not supported".into());
                        }
                    }
                }
                vtx_base += list.vtx_buffer().len();
                idx_base += list.idx_buffer().len();
            }
        }
        Ok(())
    }
}

impl Renderer for D3d11 {
    fn adapter(&self) -> Arc<str> {
        Arc::clone(&self.adapter)
    }

    fn render(
        &mut self,
        event_loop: &ActiveEventLoop,
        platform: &WinitPlatform,
        frame: FrameToken<'_>,
    ) -> Result<(), Error> {
        let mut frame = self.reconcile(frame)?;
        let (updated, faults) = platform
            .with_event_loop(event_loop, |_| frame.update_platform_windows())
            .into_parts();
        if let Some(fault) = faults.into_iter().next() {
            return Err(fault.into());
        }
        updated.ok_or("the platform did not update its windows")?;
        self.draw_windows(platform)
    }

    fn shutdown(&mut self, _imgui: &mut Context) -> Result<(), Error> {
        self.windows.clear();
        Ok(())
    }
}

fn create_device(
    driver: D3D_DRIVER_TYPE,
    kind: &'static str,
) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext, &'static str)> {
    let (mut device, mut context) = (None, None);
    // SAFETY: the out-pointers outlive the call.
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    Ok((device.unwrap(), context.unwrap(), kind))
}

fn hwnd(window: &Window) -> Result<HWND, Error> {
    match window.window_handle()?.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as _)),
        _ => Err("not a Win32 window".into()),
    }
}

/// Copies `slices` back to back into a buffer reserved for all of them.
///
/// # Safety
///
/// `buffer` must hold at least the slices' combined size.
unsafe fn upload<'a, T: 'a + Copy>(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    slices: impl Iterator<Item = &'a [T]>,
) -> Result<(), Error> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        let mut out = mapped.pData.cast::<T>();
        for slice in slices {
            std::ptr::copy_nonoverlapping(slice.as_ptr(), out, slice.len());
            out = out.add(slice.len());
        }
        context.Unmap(buffer, 0);
    }
    Ok(())
}

/// Pixels as RGBA rows of `width * 4` bytes. Alpha-only pixels become white.
fn to_rgba(
    format: TextureFormat,
    width: u32,
    height: u32,
    row_pitch: usize,
    pixels: &[u8],
) -> Vec<u8> {
    let (width, height) = (width as usize, height as usize);
    let bpp = match format {
        TextureFormat::RGBA32 => 4,
        TextureFormat::Alpha8 => 1,
    };
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in pixels.chunks(row_pitch).take(height) {
        let row = &row[..width * bpp];
        match format {
            TextureFormat::RGBA32 => rgba.extend_from_slice(row),
            TextureFormat::Alpha8 => rgba.extend(row.iter().flat_map(|&a| [255, 255, 255, a])),
        }
    }
    rgba
}

struct Texture {
    id: u64,
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
}

impl Texture {
    fn new(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        rgba: &[u8],
        id: u64,
    ) -> Result<Self, Error> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: rgba.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let (mut texture, mut view) = (None, None);
        // SAFETY: `rgba` holds `height` rows of `width * 4` bytes.
        unsafe {
            device.CreateTexture2D(&desc, Some(&data), Some(&mut texture))?;
            let texture = texture.as_ref().unwrap();
            let view_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            };
            device.CreateShaderResourceView(texture, Some(&view_desc), Some(&mut view))?;
        }
        Ok(Self {
            id,
            texture: texture.unwrap(),
            view: view.unwrap(),
        })
    }
}

/// A window's swapchain, shown through DirectComposition.
struct Target {
    swapchain: IDXGISwapChain1,
    view: Option<ID3D11RenderTargetView>,
    size: (u32, u32),
    _visual: IDCompositionVisual,
    _target: IDCompositionTarget,
}

impl Target {
    fn new(
        device: &ID3D11Device,
        factory: &IDXGIFactory2,
        composition: &IDCompositionDevice,
        hwnd: HWND,
    ) -> Result<Self, Error> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 1,
            Height: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            ..Default::default()
        };
        // SAFETY: COM calls on live objects; `hwnd` is a live window.
        unsafe {
            let swapchain = factory.CreateSwapChainForComposition(device, &desc, None)?;
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = composition.CreateVisual()?;
            visual.SetContent(&swapchain)?;
            target.SetRoot(&visual)?;
            composition.Commit()?;
            Ok(Self {
                view: Some(render_target_view(device, &swapchain)?),
                swapchain,
                size: (1, 1),
                _visual: visual,
                _target: target,
            })
        }
    }

    fn resize(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<(), Error> {
        if self.size == (width, height) {
            return Ok(());
        }
        // The buffers can be resized only once nothing references them.
        self.view = None;
        // SAFETY: COM calls on live objects; the view is recreated for the new
        // buffers.
        unsafe {
            context.OMSetRenderTargets(None, None);
            context.Flush();
            self.swapchain.ResizeBuffers(
                0,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
            self.view = Some(render_target_view(device, &self.swapchain)?);
        }
        self.size = (width, height);
        Ok(())
    }
}

/// A render target view of the swapchain's back buffer.
///
/// # Safety
///
/// `swapchain` must belong to `device`.
unsafe fn render_target_view(
    device: &ID3D11Device,
    swapchain: &IDXGISwapChain1,
) -> Result<ID3D11RenderTargetView, Error> {
    let mut view = None;
    unsafe {
        let buffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
        device.CreateRenderTargetView(&buffer, None, Some(&mut view))?;
    }
    Ok(view.unwrap())
}

/// A vertex or index buffer rewritten every frame, grown as needed.
struct DynamicBuffer {
    bind: D3D11_BIND_FLAG,
    buffer: Option<ID3D11Buffer>,
    capacity: usize,
}

impl DynamicBuffer {
    fn new(bind: D3D11_BIND_FLAG) -> Self {
        Self {
            bind,
            buffer: None,
            capacity: 0,
        }
    }

    /// A buffer of at least `size` bytes.
    fn reserve(&mut self, device: &ID3D11Device, size: usize) -> Result<ID3D11Buffer, Error> {
        if let (Some(buffer), true) = (&self.buffer, size <= self.capacity) {
            return Ok(buffer.clone());
        }
        let capacity = size.next_power_of_two().max(64 * 1024);
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: capacity as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: self.bind.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut buffer = None;
        // SAFETY: a plain buffer creation.
        unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer))? };
        self.buffer = buffer;
        self.capacity = capacity;
        Ok(self.buffer.clone().unwrap())
    }
}

/// Shaders and fixed state for drawing ImGui's triangles.
struct Pipeline {
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    projection: ID3D11Buffer,
    blend: ID3D11BlendState,
    rasterizer: ID3D11RasterizerState,
    depth: ID3D11DepthStencilState,
    linear: ID3D11SamplerState,
    nearest: ID3D11SamplerState,
}

impl Pipeline {
    fn new(device: &ID3D11Device) -> Result<Self, Error> {
        let vs = compile(VERTEX_SHADER, s!("vs_4_0"))?;
        let ps = compile(PIXEL_SHADER, s!("ps_4_0"))?;
        let element = |name: PCSTR, format: DXGI_FORMAT, offset: usize| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            SemanticIndex: 0,
            Format: format,
            InputSlot: 0,
            AlignedByteOffset: offset as u32,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        };
        let elements = [
            element(
                s!("POSITION"),
                DXGI_FORMAT_R32G32_FLOAT,
                mem::offset_of!(sys::ImDrawVert, pos),
            ),
            element(
                s!("TEXCOORD"),
                DXGI_FORMAT_R32G32_FLOAT,
                mem::offset_of!(sys::ImDrawVert, uv),
            ),
            element(
                s!("COLOR"),
                DXGI_FORMAT_R8G8B8A8_UNORM,
                mem::offset_of!(sys::ImDrawVert, col),
            ),
        ];
        let blend = D3D11_BLEND_DESC {
            RenderTarget: [D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                // Alpha accumulates as coverage, leaving the target premultiplied
                // for DirectComposition.
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            }; 8],
            ..Default::default()
        };
        let rasterizer = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            ScissorEnable: true.into(),
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        let depth = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            StencilEnable: false.into(),
            ..Default::default()
        };
        let sampler = |filter| D3D11_SAMPLER_DESC {
            Filter: filter,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_ALWAYS,
            ..Default::default()
        };
        let projection = D3D11_BUFFER_DESC {
            ByteWidth: 64,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        // SAFETY: object creation from the descriptions above and compiled
        // bytecode.
        unsafe {
            let (mut vertex_shader, mut pixel_shader, mut layout) = (None, None, None);
            device.CreateVertexShader(&vs, None, Some(&mut vertex_shader))?;
            device.CreatePixelShader(&ps, None, Some(&mut pixel_shader))?;
            device.CreateInputLayout(&elements, &vs, Some(&mut layout))?;
            let (mut projection_buffer, mut blend_state, mut rasterizer_state, mut depth_state) =
                (None, None, None, None);
            device.CreateBuffer(&projection, None, Some(&mut projection_buffer))?;
            device.CreateBlendState(&blend, Some(&mut blend_state))?;
            device.CreateRasterizerState(&rasterizer, Some(&mut rasterizer_state))?;
            device.CreateDepthStencilState(&depth, Some(&mut depth_state))?;
            let (mut linear, mut nearest) = (None, None);
            device
                .CreateSamplerState(&sampler(D3D11_FILTER_MIN_MAG_MIP_LINEAR), Some(&mut linear))?;
            device
                .CreateSamplerState(&sampler(D3D11_FILTER_MIN_MAG_MIP_POINT), Some(&mut nearest))?;
            Ok(Self {
                vertex_shader: vertex_shader.unwrap(),
                pixel_shader: pixel_shader.unwrap(),
                layout: layout.unwrap(),
                projection: projection_buffer.unwrap(),
                blend: blend_state.unwrap(),
                rasterizer: rasterizer_state.unwrap(),
                depth: depth_state.unwrap(),
                linear: linear.unwrap(),
                nearest: nearest.unwrap(),
            })
        }
    }

    /// Sets up the context to draw `draw_data` into a target of `size`.
    ///
    /// # Safety
    ///
    /// The buffers must belong to the context's device.
    unsafe fn bind(
        &self,
        context: &ID3D11DeviceContext,
        draw_data: &DrawData,
        size: (u32, u32),
        vertices: &ID3D11Buffer,
        indices: &ID3D11Buffer,
    ) -> Result<(), Error> {
        let [l, t] = draw_data.display_pos();
        let [w, h] = draw_data.display_size();
        let (r, b) = (l + w, t + h);
        let projection: [[f32; 4]; 4] = [
            [2.0 / (r - l), 0.0, 0.0, 0.0],
            [0.0, 2.0 / (t - b), 0.0, 0.0],
            [0.0, 0.0, 0.5, 0.0],
            [(r + l) / (l - r), (t + b) / (b - t), 0.5, 1.0],
        ];
        unsafe {
            upload(context, &self.projection, std::iter::once(&projection[..]))?;
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: size.0 as f32,
                Height: size.1 as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            let stride = mem::size_of::<DrawVert>() as u32;
            context.IASetInputLayout(&self.layout);
            context.IASetVertexBuffers(
                0,
                1,
                Some(&Some(vertices.clone())),
                Some(&stride),
                Some(&0),
            );
            let index_format = match mem::size_of::<DrawIdx>() {
                2 => DXGI_FORMAT_R16_UINT,
                _ => windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
            };
            context.IASetIndexBuffer(indices, index_format, 0);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vertex_shader, None);
            context.VSSetConstantBuffers(0, Some(&[Some(self.projection.clone())]));
            context.PSSetShader(&self.pixel_shader, None);
            context.PSSetSamplers(0, Some(&[Some(self.linear.clone())]));
            context.GSSetShader(None, None);
            context.OMSetBlendState(&self.blend, Some(&[0.0; 4]), 0xffff_ffff);
            context.OMSetDepthStencilState(&self.depth, 0);
            context.RSSetState(&self.rasterizer);
        }
        Ok(())
    }
}

/// Compiles `source`'s `main` for `target`.
fn compile(source: &str, target: PCSTR) -> Result<Vec<u8>, Error> {
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: `source` outlives the call; the blobs are read within their size.
    unsafe {
        let result = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            s!("main"),
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        );
        let bytes = |blob: &ID3DBlob| {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
                .to_vec()
        };
        match (result, code) {
            (Ok(()), Some(code)) => Ok(bytes(&code)),
            (result, _) => Err(match errors {
                Some(errors) => String::from_utf8_lossy(&bytes(&errors)).into_owned().into(),
                None => result.err().map_or("no shader bytecode".into(), Into::into),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use dear_imgui_rs::FramePrepareOptions;

    use super::*;

    /// Draws a red square and a line of text into an offscreen target and
    /// reads it back.
    #[test]
    fn draws_shapes_text_and_transparency() {
        let (width, height) = (96u32, 32u32);
        let _lock = crate::gui::test_context_lock();
        let mut imgui = Context::create();
        imgui
            .set_ini_filename(None::<std::path::PathBuf>)
            .expect("disable imgui.ini");
        // As niinii's atlas: one byte per pixel, expanded on upload.
        // SAFETY: the atlas has no texture yet.
        unsafe { (*imgui.font_atlas().raw()).TexDesiredFormat = sys::ImTextureFormat_Alpha8 };
        let device = create_device(D3D_DRIVER_TYPE_WARP, "Warp").expect("WARP device");
        let mut renderer = D3d11::with_device(&mut imgui, device).expect("renderer");

        imgui.prepare_frame(
            FramePrepareOptions::new([width as f32, height as f32], 1.0 / 60.0)
                .renderer_has_textures(),
        );
        let frame = imgui.begin_frame();
        let draw_list = frame.ui().get_foreground_draw_list();
        draw_list
            .add_rect([0.0, 0.0], [16.0, 16.0], [1.0, 0.0, 0.0, 1.0])
            .filled(true)
            .build();
        draw_list.add_text([24.0, 4.0], [1.0, 1.0, 1.0, 1.0], "M");
        drop(draw_list);
        let frame = renderer.reconcile(frame).expect("texture requests");

        let target = Offscreen::new(&renderer.device, width, height);
        renderer
            .draw(&target.view, (width, height), frame.draw_data())
            .expect("draw");
        let pixels = target.read(&renderer.context);
        // BGRA, premultiplied.
        let at = |x: u32, y: u32| pixels[(y * width + x) as usize];
        assert_eq!(at(8, 8), [0, 0, 255, 255], "inside the square");
        assert_eq!(at(90, 28), [0, 0, 0, 0], "background");
        // A glyph, not the solid quad it is drawn on: inside its bounds, the
        // sampled atlas leaves pixels empty.
        let ink: Vec<(u32, u32)> = (24..60)
            .flat_map(|x| (4..20).map(move |y| (x, y)))
            .filter(|&(x, y)| at(x, y)[3] > 128)
            .collect();
        assert!(ink.len() > 10, "{} ink pixels", ink.len());
        let (x0, x1) = (
            ink.iter().map(|p| p.0).min().unwrap(),
            ink.iter().map(|p| p.0).max().unwrap(),
        );
        let (y0, y1) = (
            ink.iter().map(|p| p.1).min().unwrap(),
            ink.iter().map(|p| p.1).max().unwrap(),
        );
        let area = ((x1 - x0 + 1) * (y1 - y0 + 1)) as usize;
        assert!(
            ink.len() < area * 9 / 10,
            "{} of {area} pixels inked",
            ink.len()
        );
        assert!(
            (24..60)
                .flat_map(|x| (4..20).map(move |y| (x, y)))
                .all(|(x, y)| {
                    let [b, g, r, a] = at(x, y);
                    b <= a && g <= a && r <= a
                }),
            "colors are premultiplied"
        );
    }

    /// A render target that can be read back.
    struct Offscreen {
        texture: ID3D11Texture2D,
        staging: ID3D11Texture2D,
        view: ID3D11RenderTargetView,
        width: u32,
        height: u32,
    }

    impl Offscreen {
        fn new(device: &ID3D11Device, width: u32, height: u32) -> Self {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..desc
            };
            let (mut texture, mut staging, mut view) = (None, None, None);
            unsafe {
                device
                    .CreateTexture2D(&desc, None, Some(&mut texture))
                    .unwrap();
                device
                    .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                    .unwrap();
                device
                    .CreateRenderTargetView(texture.as_ref().unwrap(), None, Some(&mut view))
                    .unwrap();
            }
            Self {
                texture: texture.unwrap(),
                staging: staging.unwrap(),
                view: view.unwrap(),
                width,
                height,
            }
        }

        fn read(&self, context: &ID3D11DeviceContext) -> Vec<[u8; 4]> {
            let mut pixels = Vec::new();
            unsafe {
                context.CopyResource(&self.staging, &self.texture);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .unwrap();
                for y in 0..self.height as usize {
                    let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                    let row = std::slice::from_raw_parts(row, self.width as usize * 4);
                    pixels.extend(row.chunks(4).map(|p| [p[0], p[1], p[2], p[3]]));
                }
                context.Unmap(&self.staging, 0);
            }
            pixels
        }
    }
}

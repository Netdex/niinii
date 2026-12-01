//! Dear ImGui on winit + wgpu. Every ImGui window is its own native window;
//! the winit host window only anchors the main viewport and stays hidden.

mod fit;
mod focus;
mod fonts;
mod frame;
mod native;
mod render;
mod snap;
mod style;
mod textures;
mod transitions;

use std::{path::PathBuf, sync::Arc};

use dear_imgui_rs::{
    ConfigFlags, Context, SystemClipboard, Theme, TooltipHoveredFlags, TreeLineMode, Ui,
};
use dear_imgui_winit::{HiDpiMode, WinitPlatform, WinitViewportWindowConfig};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{Event, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

pub use fit::content_height;
use focus::ReturnFocus;
pub use fonts::{px, px2, FontSize};
pub use frame::Frame;
use native::NativeWindows;
use render::Renderer;
pub use style::capture_theme;
use style::StyleScale;
pub use textures::Rgba;
use textures::Textures;
use transitions::NoTransitions;

pub type Error = Box<dyn std::error::Error>;

/// Dear ImGui contexts may live on one thread at a time; unit tests that
/// create one hold this first, so the context is dropped before it is released.
#[cfg(test)]
fn test_context_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Startup configuration.
pub struct Options {
    pub title: String,
    pub ini_path: PathBuf,
    /// Applied over the default style, before scaling to the monitor.
    pub theme: Option<Theme>,
}

/// Runs the UI until a frame calls [`Frame::exit`] or the event loop ends.
pub fn run(options: Options, build: impl FnMut(&Ui, &mut Frame)) -> Result<(), Error> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut shell = Shell {
        options,
        build,
        gui: None,
        error: None,
    };
    event_loop.run_app(&mut shell)?;
    shell.error.map_or(Ok(()), Err)
}

struct Shell<F> {
    options: Options,
    build: F,
    gui: Option<Gui>,
    error: Option<Error>,
}

impl<F> Shell<F> {
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: Error) {
        self.error.get_or_insert(error);
        event_loop.exit();
    }
}

impl<F: FnMut(&Ui, &mut Frame)> ApplicationHandler for Shell<F> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gui.is_some() {
            return;
        }
        match Gui::new(event_loop, &self.options) {
            Ok(gui) => self.gui = Some(gui),
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(gui) = self.gui.as_mut() else { return };
        if let Err(error) = gui.handle_window_event(id, event) {
            self.fail(event_loop, error);
        }
    }

    // The host window is hidden and never painted, so frames are driven from
    // the loop itself; presenting to the vsynced surfaces paces it.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(gui) = self.gui.as_mut() else { return };
        match gui.frame(event_loop, &mut self.build) {
            Ok(true) => {}
            Ok(false) => event_loop.exit(),
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(mut gui) = self.gui.take() {
            if let Err(error) = gui.shutdown() {
                self.error.get_or_insert(error);
            }
        }
    }
}

struct Gui {
    host: Arc<Window>,
    renderer: Box<dyn Renderer>,
    platform: WinitPlatform,
    native: NativeWindows,
    focus: ReturnFocus,
    _transitions: NoTransitions,
    /// DPI of the primary monitor at startup, which the style is scaled to.
    dpi: f32,
    style: StyleScale,
    adapter: Arc<str>,
    /// Declared by the previous frame.
    text_scale: f32,
    textures: Textures,
    // Dropped last: the platform and renderer hold state registered with it.
    imgui: Context,
}

impl Gui {
    fn new(event_loop: &ActiveEventLoop, options: &Options) -> Result<Self, Error> {
        let host = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title(options.title.clone())
                    .with_visible(false)
                    .with_decorations(false)
                    .with_position(PhysicalPosition::new(0, 0))
                    .with_inner_size(PhysicalSize::new(1, 1)),
            )?,
        );

        let mut imgui = Context::create();
        imgui.set_ini_filename(Some(options.ini_path.clone()))?;
        imgui.set_clipboard_backend(SystemClipboard::new()?);
        imgui.enable_multi_viewport();
        {
            let io = imgui.io_mut();
            let mut flags = io.config_flags();
            flags.insert(ConfigFlags::DOCKING_ENABLE);
            io.set_config_flags(flags);
            io.set_config_viewports_no_auto_merge(true);
            // Windows opt back in with a window class clearing NO_TASK_BAR_ICON.
            io.set_config_viewports_no_task_bar_icon(true);
            io.set_config_dpi_scale_fonts(true);
            io.set_config_dpi_scale_viewports(true);
            io.set_font_allow_user_scaling(true);
            // Enter submits a text field without leaving it, so the next line
            // can be typed straight away.
            io.set_config_input_text_enter_keep_active(true);
        }
        let dpi = host.scale_factor() as f32;
        imgui
            .style_mut()
            .set_tree_lines_mode(TreeLineMode::TO_NODES);
        imgui.style_mut().set_font_scale_dpi(dpi);
        // Tooltips show at once, without waiting for the mouse to rest.
        imgui
            .style_mut()
            .set_hover_flags_for_tooltip_mouse(TooltipHoveredFlags::ALLOW_WHEN_DISABLED);
        let style = StyleScale::new(&mut imgui, options.theme.clone(), dpi);
        fonts::load(&mut imgui);

        let transitions = NoTransitions::install()?;
        let mut platform = WinitPlatform::new(&mut imgui)?;
        platform.attach_window(Arc::clone(&host), HiDpiMode::Default, &mut imgui)?;
        platform.set_viewport_window_config(WinitViewportWindowConfig {
            transparent: true,
            ..Default::default()
        })?;
        platform.enable_viewports(&mut imgui)?;

        let renderer = render::create(&host, &mut imgui, &platform)?;
        let adapter = renderer.adapter();

        Ok(Self {
            host,
            renderer,
            platform,
            native: NativeWindows::default(),
            focus: ReturnFocus::default(),
            _transitions: transitions,
            dpi,
            style,
            adapter,
            text_scale: 1.0,
            textures: Textures::default(),
            imgui,
        })
    }

    fn handle_window_event(&mut self, id: WindowId, event: WindowEvent) -> Result<(), Error> {
        let event: Event<()> = Event::WindowEvent {
            window_id: id,
            event,
        };
        self.platform.handle_event(&mut self.imgui, &event)?;
        Ok(())
    }

    /// Builds and presents one frame. Returns false once the UI asked to exit.
    fn frame(
        &mut self,
        event_loop: &ActiveEventLoop,
        build: &mut impl FnMut(&Ui, &mut Frame),
    ) -> Result<bool, Error> {
        self.platform.prepare_frame(&mut self.imgui, &self.host)?;
        self.imgui.style_mut().set_font_scale_main(self.text_scale);
        self.style
            .update(&mut self.imgui, self.dpi * self.text_scale);
        let mut declared = Frame::new(
            self.style.applied(),
            Arc::clone(&self.adapter),
            std::mem::take(&mut self.textures),
        );
        let frame = self.imgui.begin_frame();
        snap::windows(frame.ui(), px(frame.ui(), 16.0));
        build(frame.ui(), &mut declared);
        let io = frame.ui().io();
        if self.focus.update(
            io.want_capture_mouse() || io.want_capture_keyboard(),
            declared.on_top(),
        ) {
            self.native.raise_now();
        }
        self.platform.prepare_render(frame.ui(), &self.host)?;
        self.text_scale = declared.text_scale();
        if let Some(theme) = declared.take_saved_theme() {
            self.style.set_theme(theme);
        }

        self.renderer.render(event_loop, &self.platform, frame)?;
        self.textures = declared.take_textures();
        self.textures.sync(&mut self.imgui)?;
        // After the viewport update, so windows created this frame are covered.
        self.native.reconcile(&self.platform, &declared)?;
        Ok(!declared.exit_requested())
    }

    fn shutdown(&mut self) -> Result<(), Error> {
        self.renderer.shutdown(&mut self.imgui)?;
        self.platform.disable_viewports(&mut self.imgui)?;
        self.platform.shutdown(&mut self.imgui)?;
        Ok(())
    }
}

use std::io::Read;

use dear_imgui_rs::{sys, Context, FontConfig, FontSource, Ui};
use flate2::bufread::GzDecoder;

const SARASA_MONO_J: &[u8] = include_bytes!("../../res/sarasa-mono-j-regular.ttf.gz");

/// A text size before DPI and user scaling. There is a single font; glyphs
/// are rasterized at whatever size text is drawn, on first use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSize(f32);

impl FontSize {
    pub const BODY: FontSize = FontSize(18.0);
    pub const KANJI: FontSize = FontSize(38.0);

    pub const fn scaled(self, scale: f32) -> FontSize {
        FontSize(self.0 * scale)
    }

    /// Runs `f` with text drawn at this size.
    pub fn with<R>(self, ui: &Ui, f: impl FnOnce() -> R) -> R {
        ui.with_font_and_size(None, self.0, f)
    }
}

/// Converts a length written for 100% scale into pixels at the current scale,
/// which follows the monitor's DPI and the user's text scaling but not the
/// font in use.
pub fn px(ui: &Ui, length: f32) -> f32 {
    let style = unsafe { ui.style() };
    length * style.font_scale_dpi() * style.font_scale_main()
}

/// [`px`] for both components of a size.
pub fn px2(ui: &Ui, [w, h]: [f32; 2]) -> [f32; 2] {
    [px(ui, w), px(ui, h)]
}

/// Side of the atlas texture at startup. Large enough for a session's kanji
/// at 100% scale, so the atlas rarely has to make space: doing so discards
/// sizes not drawn in the last two frames, and Dear ImGui's FreeType loader
/// can then rasterize glyphs at another size's scale.
const ATLAS_SIZE: i32 = 2048;

/// Installs the CJK font as the default font.
pub(super) fn load(imgui: &mut Context) {
    let atlas = imgui.font_atlas().raw();
    // SAFETY: the atlas belongs to `imgui` and has no texture yet; these only
    // shape the texture it creates. The font has no color glyphs, so one
    // byte per pixel is enough.
    unsafe {
        (*atlas).TexMinWidth = ATLAS_SIZE;
        (*atlas).TexMinHeight = ATLAS_SIZE;
        (*atlas).TexDesiredFormat = sys::ImTextureFormat_Alpha8;
    }
    let mut ttf = Vec::new();
    GzDecoder::new(SARASA_MONO_J)
        .read_to_end(&mut ttf)
        .expect("embedded font is valid gzip");
    let config = FontConfig::new().name("Sarasa Mono J");
    // SAFETY: `ttf` is a complete TrueType font and outlives `add_font`, which
    // copies it into the atlas.
    let source =
        unsafe { FontSource::ttf_data_with_size(&ttf, FontSize::BODY.0) }.with_config(config);
    imgui.font_atlas().add_font(&[source]);
}

use dear_imgui_rs::*;

use super::{
    mixins::{text_disabled_wrapped, wrap_bullet},
    panel::{Panel, Sizing, TextSize},
    shortcuts::Action,
};

pub const SIZING: Sizing = Sizing {
    default: Some(TextSize::new(52.0, 20.0)),
    min: TextSize::new(40.0, 10.0),
};

/// Usage notes, shortcuts and credits.
/// `adapter` names the GPU adapter rendering the windows.
pub fn show(panel: &mut Panel, ui: &Ui, adapter: &str) {
    panel.show(
        ui,
        WindowFlags::empty(),
        || {
                ui.text(concat!("niinii ", env!("CARGO_PKG_VERSION")));
                ui.text(concat!("By ", env!("CARGO_PKG_AUTHORS")));
                ui.text_link_open_url("github.com/Netdex/niinii", "https://github.com/Netdex/niinii");
                text_disabled_wrapped(ui, format!("Renderer: {adapter}"));
                ui.separator();

                if ui.collapsing_header("Usage", TreeNodeFlags::DEFAULT_OPEN) {
                    wrap_bullet(ui, "Options > Watch clipboard: gloss copied text. Options > Show input: type text.");
                    wrap_bullet(ui, "Hover a word: dictionary entry. Click: open the entry in its own window.");
                    wrap_bullet(ui, "Translate: translate the shown line. Auto-translate: translate every new line. Translator settings: Options > Translator.");
                    wrap_bullet(ui, "< and >: previous and next line. Line count: pick a line.");
                }

                if ui.collapsing_header("Keyboard shortcuts", TreeNodeFlags::DEFAULT_OPEN) {
                    text_disabled_wrapped(ui, "When a niinii window has focus, outside text fields.");
                    if let Some(_table) =
                        ui.begin_table_with_flags("shortcuts", 2, TableFlags::NO_SAVED_SETTINGS)
                    {
                        // Fixed with no width given: imgui fits it to the keys.
                        ui.table_setup_column(
                            "key",
                            TableColumnFlags::NONE,
                            Some(TableColumnWidth::Fixed(0.0)),
                        );
                        ui.table_setup_column(
                            "action",
                            TableColumnFlags::NONE,
                            Some(TableColumnWidth::Stretch(1.0)),
                        );
                        for action in Action::all() {
                            ui.table_next_column();
                            ui.text(action.key_name(ui));
                            ui.table_next_column();
                            ui.text_wrapped(action.description());
                        }
                        // Polled from the OS, so it works while the game has focus.
                        ui.table_next_column();
                        ui.text("ScrLk");
                        ui.table_next_column();
                        ui.text_wrapped("Toggle interaction (any window)");
                    }
                }

                if ui.collapsing_header("Credits", TreeNodeFlags::DEFAULT_OPEN) {
                    wrap_bullet(ui, "Segmentation: Ichiran (github.com/tshatrov/ichiran)");
                    wrap_bullet(ui, "JMdict and KANJIDIC2 dictionary files are the property of the Electronic Dictionary Research and Development Group (edrdg.org), used in conformance with the Group's licence.");
                    wrap_bullet(ui, "Character data: VNDB (vndb.org)");
                    wrap_bullet(ui, "Third-party licenses: NOTICE");
                }
        },
    );
}

use crate::gui::{px, px2, Frame};
use dear_imgui_rs::*;

use std::sync::Arc;

use ichiran::prelude::Ichiran;

use crate::{
    settings::Settings,
    translator::ChatHandle,
    view::{
        mixins::{error_note, form_cell, form_grid},
        panel::{Panel, Sizing, TextSize},
    },
    vndb::{
        self, clean_description, Cover, SearchParams, SortKey, VnSummary, VndbHandle, VndbState,
    },
};

const SORT_OPTIONS: &[(SortKey, &str)] = &[
    (SortKey::SearchRank, "search rank"),
    (SortKey::Title, "title"),
    (SortKey::Released, "released"),
    (SortKey::Rating, "rating"),
    (SortKey::VoteCount, "vote count"),
    (SortKey::Popularity, "popularity"),
];

const LENGTH_OPTIONS: &[(u8, &str)] = &[
    (1, "very short"),
    (2, "short"),
    (3, "medium"),
    (4, "long"),
    (5, "very long"),
];

const LANG_OPTIONS: &[&str] = &[
    "en", "ja", "zh-Hans", "zh-Hant", "ko", "fr", "de", "es", "it", "ru", "pt-br", "pt-pt", "nl",
    "pl", "sv", "fi", "tr", "vi", "th", "id", "ar", "cs", "hu", "uk",
];

const PLATFORM_OPTIONS: &[&str] = &[
    "win", "lin", "mac", "web", "ios", "and", "swi", "ps5", "ps4", "ps3", "ps2", "ps1", "psp",
    "psv", "n3d", "nds", "xb1", "xbo", "x36", "xbx", "dvd", "drc", "dos", "fmt", "mob", "oth",
];

pub const SIZING: Sizing = Sizing {
    default: None,
    min: TextSize::new(80.0, 18.0),
};

pub struct VndbView {
    params: SearchParams,
    vndb: VndbHandle,
}

impl VndbView {
    /// Create the view and spawn the VNDB writer task.
    ///
    /// `translator` receives the active VN's prompt fragment via
    /// `set_system_addendum`.
    /// `ichiran` is used to push character names into the dictionary whenever
    /// the active VN changes, so the segmenter recognises them as proper nouns.
    pub fn new(translator: ChatHandle, ichiran: Ichiran, settings: &Settings) -> Self {
        let vndb = vndb::spawn(
            move |prompt: Option<Arc<str>>| {
                translator.set_system_addendum(prompt);
            },
            ichiran,
        );
        if let Some(id) = settings.vndb_active_id.clone() {
            vndb.set_active_by_id(id);
        }
        Self {
            params: SearchParams::default(),
            vndb,
        }
    }

    /// Menu-bar label naming the VN whose characters the translator uses.
    /// Opens the window when clicked.
    pub fn show_status(&self, panel: &mut Panel, ui: &Ui) {
        let state = self.vndb.state();
        let label = match (&state.active, state.loading_active) {
            (_, true) => "loading VN...",
            (Some(active), false) => active.summary.title.as_str(),
            (None, false) => "no VN",
        };
        let _dim = state.active.is_none().then(|| {
            ui.push_style_color(StyleColor::Text, ui.style_color(StyleColor::TextDisabled))
        });
        if ui.menu_item(format!("{label}##vndb_status")) {
            panel.open();
        }
    }

    pub fn show(&mut self, panel: &mut Panel, ui: &Ui, frame: &mut Frame, settings: &mut Settings) {
        panel.show(ui, WindowFlags::empty(), || {
            self.contents(ui, frame, settings)
        });
    }

    fn contents(&mut self, ui: &Ui, frame: &mut Frame, settings: &mut Settings) {
        let vndb = &self.vndb;
        let state = vndb.state();

        let style = unsafe { ui.style() };
        let search = "Search";
        let button_width = ui.calc_text_size(search)[0] + 2.0 * style.frame_padding()[0];
        ui.set_next_item_width(-(button_width + style.item_spacing()[0]));
        let submitted = ui
            .input_text("##query", &mut self.params.query)
            .enter_returns_true(true)
            .hint("Search visual novel...")
            .build();
        ui.same_line();
        let clicked = ui.button(search);
        if (submitted || clicked) && !self.params.query.trim().is_empty() {
            vndb.search(self.params.clone());
        }

        let params = &mut self.params;
        form_grid(ui, "filters", 2, || {
            form_cell(ui, "Language", || {
                multi_select_str(ui, "##lang", LANG_OPTIONS, &mut params.langs)
            });
            form_cell(ui, "Platform", || {
                multi_select_str(ui, "##platform", PLATFORM_OPTIONS, &mut params.platforms)
            });
            form_cell(ui, "Length", || {
                multi_select_length(ui, &mut params.lengths)
            });
            form_cell(ui, "Sort", || {
                let reverse = "Reverse";
                let reverse_width = ui.frame_height()
                    + style.item_inner_spacing()[0]
                    + ui.calc_text_size(reverse)[0];
                ui.set_next_item_width(-(reverse_width + style.item_spacing()[0]));
                sort_combo(ui, &mut params.sort);
                ui.same_line();
                ui.checkbox(reverse, &mut params.reverse);
            });
        });
        if state.searching {
            ui.text_disabled("searching...");
        }

        if let Some(active) = &state.active {
            ui.separator_with_text("Active");
            let vn = &active.summary;
            let flags = TableOptions::default().flags(TableFlags::BORDERS);
            let _padding = ui.push_style_var(StyleVar::CellPadding(px2(ui, [6.0, 6.0])));
            if let Some(_t) = ui.begin_table_with_flags("active", 2, flags) {
                ui.table_setup_column_fixed_width(
                    "card",
                    TableColumnFlags::empty(),
                    px(ui, CARD_WIDTH),
                );
                ui.table_setup_column_stretch_weight("description", TableColumnFlags::empty(), 1.0);
                ui.table_next_column();
                // As a selected result is.
                ui.table_set_row_bg0_color(ui.style_color(StyleColor::Header));
                let drawn = card(ui, frame, vn, state.cover(vn), &card_lines(vn), || {
                    let id = &vn.id;
                    ui.text_link_open_url(id, format!("https://vndb.org/{id}"));
                    ui.same_line();
                    if state.loading_active {
                        ui.text_disabled("loading characters...");
                    } else {
                        ui.text_disabled(format!("{} characters", active.characters.len()));
                    }
                    ui.same_line();
                    if ui.small_button("Clear") {
                        vndb.clear_active();
                        settings.vndb_active_id = None;
                    }
                });
                if drawn.cover_hovered && ui.is_window_hovered() {
                    vndb.preview(vn);
                    ui.tooltip(|| cover_preview(ui, frame, &state, vn));
                }
                ui.table_next_column();
                // As tall as the card, scrolling the rest.
                ui.child_window("description")
                    .size([0.0, drawn.height])
                    .build(ui, || {
                        let description = vn
                            .description
                            .as_deref()
                            .map(clean_description)
                            .unwrap_or_default();
                        ui.text_wrapped(description);
                    });
            }
        }

        if let Some(err) = &state.last_error {
            error_note(ui, &format!("vndb: {err}"));
        }

        ui.separator_with_text("Results");
        let grid = results_grid(ui, frame, &state);
        if let Some(vn) = grid.previewed {
            vndb.preview(vn);
        }
        if let Some(vn) = grid.clicked {
            settings.vndb_active_id = Some(vn.id.clone());
            vndb.set_active(vn.clone());
        }
    }
}

/// Box a cover is fitted into, at 100% scale.
const COVER: [f32; 2] = [100.0, 140.0];
/// Box a hovered cover is shown larger in, at 100% scale.
const PREVIEW: [f32; 2] = [360.0, 500.0];
/// Narrowest card, at 100% scale.
const CARD_WIDTH: f32 = 340.0;

#[derive(Default)]
pub struct Grid<'a> {
    pub clicked: Option<&'a VnSummary>,
    /// The result whose cover is shown larger.
    pub previewed: Option<&'a VnSummary>,
}

/// A card per search result, in as many columns as fit.
pub fn results_grid<'a>(ui: &Ui, frame: &mut Frame, state: &'a VndbState) -> Grid<'a> {
    let active = state.active.as_ref().map(|a| a.summary.id.as_str());
    let cover = px2(ui, COVER);
    let spacing = unsafe { ui.style() }.item_spacing();
    let columns = (ui.content_region_avail()[0] / px(ui, CARD_WIDTH)).max(1.0) as usize;
    let flags = TableOptions::default()
        .flags(TableFlags::SCROLL_Y | TableFlags::BORDERS)
        .sizing_policy(TableSizingPolicy::StretchSame);
    // Rows read it as they begin, so it stays pushed until the table ends.
    let _padding = ui.push_style_var(StyleVar::CellPadding(px2(ui, [6.0, 6.0])));
    let Some(_t) = ui.begin_table_with_flags("results", columns, flags) else {
        return Grid::default();
    };
    let mut grid = Grid::default();
    for vn in &state.search_results {
        ui.table_next_column();
        let start = ui.cursor_screen_pos();
        let width = ui.content_region_avail()[0];
        let lines = card_lines(vn);
        // Wrapped as `text_wrapped` wraps them, beside the cover.
        let wrap = width - cover[0] - spacing[0];
        let text_height = lines
            .iter()
            .map(|(text, _)| ui.calc_text_size_with_opts(text, false, wrap)[1])
            .sum::<f32>()
            + spacing[1] * lines.len().saturating_sub(1) as f32;
        let size = [width, cover[1].max(text_height)];
        // First, so it can be hovered and clicked anywhere in the card.
        if ui
            .selectable_config(format!("##{}", vn.id))
            .selected(active == Some(vn.id.as_str()))
            .size(size)
            .build()
        {
            grid.clicked = Some(vn);
        }
        let tooltip = ui.is_item_hovered_with_flags(ItemHoveredFlags::FOR_TOOLTIP);
        ui.set_cursor_screen_pos(start);
        let drawn = card(ui, frame, vn, state.cover(vn), &lines, || {});
        if tooltip && drawn.cover_hovered {
            grid.previewed = Some(vn);
            ui.tooltip(|| cover_preview(ui, frame, state, vn));
        } else if tooltip {
            ui.tooltip(|| details_tooltip(ui, vn, state.cover(vn)));
        }
    }
    grid
}

/// `vn`'s cover, large: full size once downloaded, its thumbnail until then.
fn cover_preview(ui: &Ui, frame: &mut Frame, state: &VndbState, vn: &VnSummary) {
    let full = state.full_cover(vn);
    let cover = match full {
        Some(Cover::Ready(_)) => full,
        _ => state.cover(vn),
    };
    let mut size = px2(ui, PREVIEW);
    if let Some(Cover::Ready(rgba)) = cover {
        let (w, h) = (rgba.width as f32, rgba.height as f32);
        let scale = (size[0] / w).min(size[1] / h);
        size = [w * scale, h * scale];
    }
    cover_box(ui, frame, cover, size);
    if let Some(Cover::Failed(err)) = full {
        error_note(ui, &format!("cover: {err}"));
    }
}

struct Card {
    height: f32,
    cover_hovered: bool,
}

/// `vn`'s cover with `lines` wrapped beside it, then whatever `below` draws.
fn card(
    ui: &Ui,
    frame: &mut Frame,
    vn: &VnSummary,
    cover: Option<&Cover>,
    lines: &[(String, bool)],
    below: impl FnOnce(),
) -> Card {
    let _id = ui.push_id(&vn.id);
    let top = ui.cursor_screen_pos()[1];
    cover_box(ui, frame, cover, px2(ui, COVER));
    let cover_hovered = ui.is_mouse_hovering_rect(ui.item_rect_min(), ui.item_rect_max());
    let cover_bottom = ui.item_rect_max()[1];
    ui.same_line();
    ui.group(|| {
        for (text, dim) in lines {
            let _c = dim.then(|| {
                ui.push_style_color(StyleColor::Text, ui.style_color(StyleColor::TextDisabled))
            });
            ui.text_wrapped(text);
        }
        below();
    });
    Card {
        height: cover_bottom.max(ui.item_rect_max()[1]) - top,
        cover_hovered,
    }
}

/// A card's text, each line with whether it is dimmed.
fn card_lines(vn: &VnSummary) -> Vec<(String, bool)> {
    let mut lines = vec![(vn.title.clone(), false)];
    if let Some(alt) = vn.alttitle.as_ref().filter(|s| !s.is_empty()) {
        lines.push((alt.clone(), true));
    }
    let mut facts: Vec<String> = Vec::new();
    facts.extend(vn.released.clone());
    facts.extend(vn.length_label().map(str::to_owned));
    match (vn.rating, vn.votecount) {
        (Some(r), Some(v)) => facts.push(format!("{:.1} ({v})", r / 10.0)),
        (Some(r), None) => facts.push(format!("{:.1}", r / 10.0)),
        _ => {}
    }
    if !facts.is_empty() {
        lines.push((facts.join("  "), false));
    }
    if !vn.platforms.is_empty() {
        lines.push((vn.platforms.join(", "), true));
    }
    if !vn.developers.is_empty() {
        let devs: Vec<&str> = vn.developers.iter().map(|d| d.name.as_str()).collect();
        lines.push((devs.join(", "), false));
    }
    lines
}

/// `cover` fitted into a box of `size`, at its top and centered across.
fn cover_box(ui: &Ui, frame: &mut Frame, cover: Option<&Cover>, size: [f32; 2]) {
    let start = ui.cursor_screen_pos();
    let texture = match cover {
        Some(Cover::Ready(rgba)) => frame.texture(rgba).map(|texture| (texture, rgba)),
        _ => None,
    };
    if let Some((texture, rgba)) = texture {
        let (w, h) = (rgba.width as f32, rgba.height as f32);
        let scale = (size[0] / w).min(size[1] / h);
        let fitted = [w * scale, h * scale];
        ui.set_cursor_screen_pos([start[0] + (size[0] - fitted[0]) / 2.0, start[1]]);
        ui.image(texture, fitted);
    } else {
        let label = match cover {
            None => "no cover",
            Some(Cover::Failed(_)) => "cover failed",
            _ => "",
        };
        ui.text_disabled(label);
    }
    ui.set_cursor_screen_pos(start);
    ui.dummy(size);
}

fn details_tooltip(ui: &Ui, vn: &VnSummary, cover: Option<&Cover>) {
    // `text` rather than `text_wrapped`, which wraps at the window's edge: a
    // tooltip's width comes from its content.
    let _w = ui.push_text_wrap_pos(px(ui, 400.0));
    ui.text(&vn.title);
    if let Some(alt) = vn.alttitle.as_ref().filter(|s| !s.is_empty()) {
        ui.text_disabled(alt);
    }
    let cleaned = vn
        .description
        .as_deref()
        .map(clean_description)
        .unwrap_or_default();
    if !cleaned.is_empty() {
        ui.separator();
        ui.text(&cleaned);
    }
    if let Some(Cover::Failed(err)) = cover {
        ui.separator();
        error_note(ui, &format!("cover: {err}"));
    }
}

fn sort_combo(ui: &Ui, current: &mut SortKey) {
    let label = SORT_OPTIONS
        .iter()
        .find(|(k, _)| k == current)
        .map(|(_, l)| *l)
        .unwrap_or("");
    if let Some(_t) = ui.begin_combo("##sort", label) {
        for (k, l) in SORT_OPTIONS {
            let selected = k == current;
            if selected {
                ui.set_item_default_focus();
            }
            if ui.selectable_config(*l).selected(selected).build() {
                *current = *k;
            }
        }
    }
}

fn multi_select_str(ui: &Ui, label: &str, options: &[&'static str], selected: &mut Vec<String>) {
    let preview = if selected.is_empty() {
        "any".to_owned()
    } else {
        selected.join(", ")
    };
    if let Some(_combo) = ui.begin_combo(label, preview) {
        if let Some(_t) = ui.begin_table_with_flags(
            "opts",
            4,
            TableOptions::default().sizing_policy(TableSizingPolicy::FixedFit),
        ) {
            for opt in options {
                ui.table_next_column();
                let mut checked = selected.iter().any(|s| s == opt);
                if ui.checkbox(*opt, &mut checked) {
                    if checked {
                        if !selected.iter().any(|s| s == opt) {
                            selected.push((*opt).to_string());
                        }
                    } else {
                        selected.retain(|s| s != opt);
                    }
                }
            }
        }
        ui.separator();
        if ui.button("Clear") {
            selected.clear();
        }
    }
}

fn multi_select_length(ui: &Ui, selected: &mut Vec<u8>) {
    let preview = if selected.is_empty() {
        "any".to_owned()
    } else {
        selected
            .iter()
            .filter_map(|n| LENGTH_OPTIONS.iter().find(|(v, _)| v == n).map(|(_, l)| *l))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(_combo) = ui.begin_combo("##length", preview) {
        for (v, l) in LENGTH_OPTIONS {
            let mut checked = selected.contains(v);
            if ui.checkbox(*l, &mut checked) {
                if checked {
                    if !selected.contains(v) {
                        selected.push(*v);
                    }
                } else {
                    selected.retain(|x| x != v);
                }
            }
        }
        ui.separator();
        if ui.button("Clear") {
            selected.clear();
        }
    }
}

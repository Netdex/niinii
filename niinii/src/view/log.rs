use std::{collections::VecDeque, ffi::CString, ops::Range, sync::Arc};

use dear_imgui_rs::*;
use tracing::Level;

use super::panel::{Panel, Sizing, TextSize};
use crate::logging::{self, Record};

pub const SIZING: Sizing = Sizing {
    default: Some(TextSize::new(110.0, 24.0)),
    min: TextSize::new(50.0, 8.0),
};

const LEVELS: [&str; 4] = ["Error", "Warn", "Info", "Debug"];

fn level_index(level: Level) -> usize {
    match level {
        Level::ERROR => 0,
        Level::WARN => 1,
        Level::INFO => 2,
        _ => 3,
    }
}

fn level_color(ui: &Ui, level: Level) -> [f32; 4] {
    ui.style_color(match level {
        Level::ERROR => StyleColor::PlotLinesHovered,
        Level::WARN => StyleColor::PlotHistogram,
        Level::INFO => StyleColor::Text,
        _ => StyleColor::TextDisabled,
    })
}

/// One line of a record's text, so every row is one text line high.
struct Row {
    record: Arc<Record>,
    line: Range<usize>,
}

impl Row {
    fn text(&self) -> String {
        let line = &self.record.text[self.line.clone()];
        if self.line.start == 0 {
            format!(
                "{:>9.3} {:<5} {}: {line}",
                self.record.elapsed.as_secs_f64(),
                self.record.level.as_str(),
                self.record.target,
            )
        } else {
            format!("{:16}{line}", "")
        }
    }
}

/// Captured log events, filtered by level and text.
pub struct LogView {
    /// Created on the UI thread, which it is bound to.
    filter: Option<TextFilter>,
    levels: [bool; 4],
    rows: VecDeque<Row>,
    /// The `seq` of the next record to check against the filters.
    next_seq: u64,
}

impl Default for LogView {
    fn default() -> Self {
        Self::new()
    }
}

impl LogView {
    pub fn new() -> Self {
        Self {
            filter: None,
            levels: [true; 4],
            rows: VecDeque::new(),
            next_seq: 0,
        }
    }

    pub fn show(&mut self, panel: &mut Panel, ui: &Ui) {
        panel.show(ui, WindowFlags::empty(), || self.contents(ui));
    }

    fn contents(&mut self, ui: &Ui) {
        let mut rebuild = false;
        for (level, shown) in LEVELS.iter().zip(&mut self.levels) {
            rebuild |= ui.checkbox(level, shown);
            ui.same_line();
        }
        let clear = ui.button("Clear");
        ui.same_line();
        let copy = ui.button("Copy");
        ui.same_line();
        let filter = self
            .filter
            .get_or_insert_with(|| TextFilter::new("##filter"));
        ui.set_next_item_width(-f32::MIN_POSITIVE);
        rebuild |= filter.draw_with_hint(ui, "Filter (inc,-exc)");

        self.update(clear, rebuild);
        if copy {
            self.copy();
        }

        ui.separator();
        ui.child_window("records")
            .flags(WindowFlags::HORIZONTAL_SCROLLBAR)
            .build(ui, || {
                let at_bottom = ui.scroll_y() >= ui.scroll_max_y();
                for idx in ListClipper::new(self.rows.len()).begin(ui).iter() {
                    let row = &self.rows[idx];
                    ui.text_colored(level_color(ui, row.record.level), row.text());
                }
                if at_bottom {
                    ui.set_scroll_here_y(1.0);
                }
            });
    }

    /// Takes in records captured since the last frame and drops rows whose
    /// records are gone.
    fn update(&mut self, clear: bool, rebuild: bool) {
        let mut records = logging::records();
        if clear {
            records.clear();
        }
        if clear || rebuild {
            self.rows.clear();
            self.next_seq = 0;
        }
        let first = records.first_seq();
        while self.rows.front().is_some_and(|row| row.record.seq < first) {
            self.rows.pop_front();
        }
        let new: Vec<_> = records.since(self.next_seq).cloned().collect();
        self.next_seq = records.next_seq();
        drop(records);

        for record in new {
            if self.passes(&record) {
                let mut start = 0;
                for line in record.text.split('\n') {
                    let end = start + line.len();
                    self.rows.push_back(Row {
                        record: record.clone(),
                        line: start..end,
                    });
                    start = end + 1;
                }
            }
        }
    }

    fn passes(&self, record: &Record) -> bool {
        self.levels[level_index(record.level)]
            && self.filter.as_ref().is_none_or(|filter| {
                filter.pass_filter(&format!("{}: {}", record.target, record.text))
            })
    }

    fn copy(&self) {
        let mut text = String::new();
        for row in &self.rows {
            text.push_str(&row.text());
            text.push('\n');
        }
        let text = CString::new(text.replace('\0', "?")).expect("NULs replaced");
        // SAFETY: called on the UI thread during a frame; ImGui copies the text.
        unsafe { sys::igSetClipboardText(text.as_ptr()) };
    }

    /// The rows shown, as they are drawn.
    pub fn rows(&self) -> impl Iterator<Item = String> + '_ {
        self.rows.iter().map(Row::text)
    }
}

use dear_imgui_rs::*;

use super::panel::TextSize;

/// The dropdown's width, and how many lines it shows before scrolling.
const SIZE: TextSize = TextSize::new(71.0, 18.0);

/// The line count in the menu bar. Clicking it drops down the lines with their
/// translations, one row each, oldest first; the mouse wheel over it steps
/// through them. `shown` is the index of the line being shown, and `line`
/// gives a line's text and translation by index. Returns the line to show.
pub fn menu<'a>(
    ui: &Ui,
    shown: usize,
    len: usize,
    line: impl Fn(usize) -> (&'a str, Option<String>),
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let Some(_menu) = ui.begin_menu(format!("{}/{len}###lines", shown + 1)) else {
        if ui.is_item_hovered() {
            // Claimed, so the wheel steps lines instead of scrolling the window.
            // SAFETY: called during a frame, right after the item it claims for.
            unsafe { sys::igSetItemKeyOwner_Nil(sys::ImGuiKey_MouseWheelY) };
            let wheel = ui.io().mouse_wheel();
            if wheel > 0.0 {
                return shown.checked_sub(1);
            }
            if wheel < 0.0 {
                return (shown + 1 < len).then_some(shown + 1);
            }
        }
        return None;
    };

    // Rows are one line, cut off at their column's edge.
    let row_height = ui.text_line_height() + 2.0 * unsafe { ui.style() }.cell_padding()[1];
    let [width, max_height] = SIZE.px(ui);
    let height = (row_height * len as f32).min(max_height);
    let flags = TableOptions::default()
        .flags(
            TableFlags::RESIZABLE
                | TableFlags::ROW_BG
                | TableFlags::BORDERS_INNER_V
                | TableFlags::SCROLL_Y,
        )
        .sizing_policy(TableSizingPolicy::StretchSame);
    let _table = ui.begin_table_with_sizing("transcript", 3, flags, [width, height], 0.0)?;
    ui.table_setup_column(
        "#",
        TableColumnFlags::NONE,
        Some(TableColumnWidth::Fixed(0.0)),
    );
    for label in ["Japanese", "English"] {
        ui.table_setup_column(
            label,
            TableColumnFlags::NONE,
            Some(TableColumnWidth::Stretch(1.0)),
        );
    }

    let mut clicked = None;
    for idx in 0..len {
        let (text, translation) = line(idx);
        let _id = ui.push_id(idx);
        ui.table_next_row();
        ui.table_next_column();
        if ui
            .selectable_config(format!("{}", idx + 1))
            .selected(idx == shown)
            .flags(SelectableFlags::SPAN_ALL_COLUMNS | SelectableFlags::ALLOW_OVERLAP)
            .build()
        {
            clicked = Some(idx);
        }
        if idx == shown && ui.is_window_appearing() {
            ui.set_scroll_here_y(0.5);
        }
        ui.table_next_column();
        ui.text(text);
        ui.table_next_column();
        if let Some(translation) = translation {
            ui.text(translation);
        }
    }
    clicked
}

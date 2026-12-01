//! UI behavior, driven headlessly by Dear ImGui Test Engine. The engine is
//! process-global, so every scenario runs inside the one test below.

use std::{collections::BTreeMap, convert::Infallible, ffi::CString, num::NonZeroU64};

use dear_imgui_reflect::{ImGuiReflect, ImGuiReflectExt, ReflectSession};
use dear_imgui_rs::{
    sys, Condition, Context, FramePrepareOptions, Key, KeyChord, MouseButton, Ui, WindowFlags,
};
use dear_imgui_test_engine::{
    RunOutcome, RunSpeed, RunnerControl, ScriptCount, ScriptTest, TestEngine, TestEngineResult,
    TestRunner,
};

use niinii::{
    gui::{content_height, Frame},
    settings::Settings,
    view::{
        help,
        log::{self as log_view, LogView},
        panel::{Panel, Sizing, TextSize},
        settings as settings_view,
        shortcuts::Action,
        transcript, vndb as vndb_view,
    },
    vndb::{VnSummary, VndbState},
};

/// Exercises the vendored reflect patches: a column layout, inline optional
/// values with their own attributes, and a field gated on another.
#[derive(Default, ImGuiReflect)]
#[imgui(grid, columns = 2, open)]
struct Sample {
    #[imgui(name = "Limit", enable_with = 7, help = "A limit")]
    limit: Option<u32>,
    #[imgui(name = "Flag")]
    flag: bool,
    #[imgui(name = "Ratio", slider, min = 0.0, max = 1.0, enable_with = 0.5)]
    ratio: Option<f32>,
    #[imgui(name = "Gated", enabled_if = self.flag)]
    gated: bool,
}

/// The parts of the app under test, drawn every frame.
struct Harness {
    sample: Sample,
    settings: Settings,
    settings_panel: Panel,
    log_panel: Panel,
    log_view: LogView,
    reflect: ReflectSession,
    field: String,
    pressed: Vec<Action>,
    lines: Vec<(String, Option<String>)>,
    /// Every line the list asked to show, in order.
    shown: Vec<usize>,
    /// Furthest the line list's table has scrolled.
    lines_scroll: f32,
    vns: VndbState,
    /// Never registers textures, so covers stay boxes.
    vn_frame: Frame,
    /// Every search result clicked, in order.
    vns_clicked: Vec<String>,
    /// Every search result whose cover was shown larger.
    vns_previewed: Vec<String>,
    /// Widest tooltip shown over the search results.
    vn_tooltip_width: f32,
    /// Search result columns whose content ran past their edge last frame.
    vn_clipped: Vec<usize>,
}

impl Harness {
    fn new() -> Self {
        Self {
            sample: Sample::default(),
            settings: Settings::default(),
            settings_panel: Panel::new("Settings", settings_view::SIZING),
            log_panel: Panel::new("Log", log_view::SIZING),
            log_view: LogView::new(),
            reflect: settings_view::reflect_session(),
            field: String::new(),
            pressed: Vec::new(),
            lines: (1..=100)
                .map(|n| (format!("line {n}"), Some(format!("translation {n}"))))
                .collect(),
            shown: Vec::new(),
            lines_scroll: 0.0,
            vns: VndbState {
                search_results: (1..=4).map(vn).collect(),
                ..Default::default()
            },
            vn_frame: Frame::default(),
            vns_clicked: Vec::new(),
            vns_previewed: Vec::new(),
            vn_tooltip_width: 0.0,
            vn_clipped: Vec::new(),
        }
    }

    fn ui(&mut self, ui: &Ui) {
        ui.window("Harness").build(|| {
            self.settings_panel.menu_item(ui);
            self.log_panel.menu_item(ui);
            ui.input_text("Field", &mut self.field).build();
            self.pressed.extend(Action::pressed(ui));
        });
        ui.window("Sample").build(|| {
            ui.inspector(&self.reflect)
                .input("Sample", &mut self.sample);
        });
        settings_view::show(
            &mut self.settings_panel,
            ui,
            &self.reflect,
            &mut self.settings,
        );
        self.log_view.show(&mut self.log_panel, ui);
        ui.window("Lines")
            .position([0.0, 0.0], Condition::Always)
            .size([400.0, 100.0], Condition::Always)
            .flags(WindowFlags::MENU_BAR)
            .build(|| {
                if let Some(_bar) = ui.begin_menu_bar() {
                    let lines = &self.lines;
                    let line = |idx: usize| (lines[idx].0.as_str(), lines[idx].1.clone());
                    let current = self.shown.last().copied().unwrap_or(0);
                    if let Some(idx) = transcript::menu(ui, current, lines.len(), line) {
                        self.shown.push(idx);
                    }
                }
            });
        self.lines_scroll = self.lines_scroll.max(table_scroll("transcript"));
        ui.window("Results")
            .position([0.0, 400.0], Condition::Always)
            // Two columns, narrow enough that titles wrap.
            .size([700.0, 240.0], Condition::Always)
            .build(|| {
                // Wider glyphs than the default font, like niinii's.
                let (clicked, previewed) = ui.with_font_and_size(None, 20.0, || {
                    let grid = vndb_view::results_grid(ui, &mut self.vn_frame, &self.vns);
                    let id = |vn: &VnSummary| vn.id.clone();
                    (grid.clicked.map(id), grid.previewed.map(id))
                });
                self.vns_clicked.extend(clicked);
                if previewed.is_some() && self.vns_previewed.last() != previewed.as_ref() {
                    self.vns_previewed.extend(previewed);
                }
                self.vn_clipped = clipped_columns(c"results");
            });
        if let Some(width) = tooltip_width() {
            self.vn_tooltip_width = self.vn_tooltip_width.max(width);
        }
    }
}

/// A search result with long fields, as VNDB returns them.
fn vn(n: usize) -> VnSummary {
    serde_json::from_value(serde_json::json!({
        "id": format!("v{n}"),
        "title": format!("A rather long visual novel title, number {n}"),
        "alttitle": format!("Original title {n}"),
        "released": "2009-10-15",
        "length": 4,
        "rating": 89.5,
        "votecount": 12345,
        "description": "A description long enough to wrap over several lines of a tooltip,             which is as wide as its wrap width rather than as its title.",
        "developers": [{ "name": "Some Developer" }, { "name": "Another Developer" }],
        "platforms": ["win", "lin", "mac", "ps3", "ps4", "psv", "swi"],
    }))
    .expect("a VnSummary")
}

/// Columns of the current window's table `id` whose content ran past their
/// edge.
fn clipped_columns(id: &std::ffi::CStr) -> Vec<usize> {
    // SAFETY: reads of table state during a frame, on the UI thread.
    unsafe {
        let Some(table) = sys::igTableFindByID(sys::igGetID_Str(id.as_ptr())).as_ref() else {
            return Vec::new();
        };
        let columns = table.Columns;
        let count = columns.DataEnd.offset_from(columns.Data) as usize;
        std::slice::from_raw_parts(columns.Data, count)
            .iter()
            .enumerate()
            .filter(|(_, column)| column.ContentMaxXUnfrozen > column.WorkMaxX + 0.5)
            .map(|(index, _)| index)
            .collect()
    }
}

/// Width of the tooltip being shown, if any.
fn tooltip_width() -> Option<f32> {
    let name = CString::new("##Tooltip_00").ok()?;
    // SAFETY: a read of window state during a frame, on the UI thread.
    let window = unsafe { sys::igFindWindowByName(name.as_ptr()).as_ref()? };
    window.Active.then_some(window.Size.x)
}

/// Windows opened at their minimum width, to check their content fits it.
struct Minimum {
    settings: Panel,
    settings_value: Settings,
    help: Panel,
    /// Per window title: content width, and the width the window has for it.
    widths: BTreeMap<&'static str, [f32; 2]>,
}

impl Minimum {
    const SETTINGS: &str = "Settings";
    const HELP: &str = "About niinii";

    fn new() -> Self {
        let at_minimum = |title, sizing: Sizing| {
            let mut panel = Panel::new(
                title,
                Sizing {
                    // Tall enough to draw everything: content scrolled out of
                    // view is skipped, so it would not be measured.
                    default: Some(TextSize::new(sizing.min.chars, 200.0)),
                    ..sizing
                },
            );
            panel.open();
            panel
        };
        Self {
            settings: at_minimum(Self::SETTINGS, settings_view::SIZING),
            settings_value: Settings::default(),
            help: at_minimum(Self::HELP, help::SIZING),
            widths: BTreeMap::new(),
        }
    }

    fn ui(&mut self, ui: &Ui, reflect: &ReflectSession) {
        settings_view::show(&mut self.settings, ui, reflect, &mut self.settings_value);
        help::show(&mut self.help, ui, "Test adapter");
        for title in [Self::SETTINGS, Self::HELP] {
            if let Some(widths) = content_widths(title) {
                self.widths.insert(title, widths);
            }
        }
    }
}

/// How wide a window's content is, and how wide the window is inside.
fn content_widths(title: &str) -> Option<[f32; 2]> {
    let name = CString::new(title).ok()?;
    // SAFETY: a read of window state between frames, on the UI thread.
    let window = unsafe { sys::igFindWindowByName(name.as_ptr()).as_ref()? };
    let inside = window.Size.x - 2.0 * window.WindowPadding.x - window.ScrollbarSizes.x;
    Some([window.ContentSize.x, inside])
}

/// Scroll of the child window that holds the table named `table`.
fn table_scroll(table: &str) -> f32 {
    // SAFETY: a read of window state on the UI thread during a frame.
    unsafe {
        let ctx = &*sys::igGetCurrentContext();
        let windows = std::slice::from_raw_parts(ctx.Windows.Data, ctx.Windows.Size as usize);
        windows
            .iter()
            .map(|&w| &*w)
            .filter(|w| {
                std::ffi::CStr::from_ptr(w.Name)
                    .to_string_lossy()
                    .contains(&format!("/{table}_"))
            })
            .map(|w| w.Scroll.y)
            .fold(0.0, f32::max)
    }
}

/// Events for the log window: one multi-line, one in a span, one per level
/// it can hide, and one from a target it does not capture at debug.
fn log_events() {
    use tracing_subscriber::prelude::*;
    let subscriber = tracing_subscriber::registry().with(niinii::logging::layer());
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(target: "niinii::test", "first
second");
        tracing::info_span!(target: "niinii::test", "outer").in_scope(|| {
            tracing::info!(target: "niinii::test", "in span");
        });
        tracing::warn!(target: "niinii::test", "skip me");
        tracing::debug!(target: "niinii::test", "hidden by level");
        tracing::debug!(target: "other", "not captured");
    });
}

fn key(key: Key) -> KeyChord {
    KeyChord::new(key)
}

fn once() -> TestEngineResult<ScriptCount> {
    ScriptCount::new(1)
}

/// Scenarios run in registration order against one harness; the checks on
/// the harness state come after the run.
fn register(engine: &mut TestEngine) -> TestEngineResult<()> {
    engine.add_script_test(
        "shortcuts",
        "plain key runs its action",
        |t: &mut ScriptTest| {
            t.set_ref("Harness")?;
            t.key_press(key(Key::T), once()?)
        },
    )?;
    engine.add_script_test("shortcuts", "typing does not run actions", |t| {
        t.set_ref("Harness")?;
        t.item_click("Field")?;
        t.key_press(key(Key::T), once()?)?;
        t.key_press(key(Key::Escape), once()?)
    })?;
    engine.add_script_test("settings", "reflected editors write settings", |t| {
        t.set_ref("Harness")?;
        t.item_click("Settings")?;
        t.set_ref("Settings")?;
        // Sections start expanded.
        t.item_set_checked("**/##Stroke text", false)?;
        t.item_set_checked("**/##Auto-translate", true)
    })?;
    engine.add_script_test("reflect", "inline option enables in columns", |t| {
        t.set_ref("Sample")?;
        t.item_set_checked("**/##Limit##enabled", true)?;
        t.item_set_checked("**/##Ratio##enabled", true)?;
        t.item_set_checked("**/##Flag", true)?;
        t.item_set_checked("**/##Gated", true)
    })?;
    engine.add_script_test("log", "log window filters events", |t| {
        t.set_ref("Harness")?;
        t.item_click("Log")?;
        t.set_ref("Log")?;
        t.item_set_checked("Debug", false)?;
        t.item_input_str("##filter", "-skip")
    })?;
    engine.add_script_test("transcript", "line list scrolls and picks", |t| {
        t.set_ref("Lines")?;
        t.item_click("**/###lines")?;
        // Inside the dropdown, which opens below the menu bar.
        t.mouse_move_to_pos(120.0, 160.0)?;
        t.mouse_wheel(0.0, -20.0)?;
        t.yield_frames(ScriptCount::new(5)?)?;
        t.mouse_click(MouseButton::Left)
    })?;
    engine.add_script_test("transcript", "wheel over the count steps lines", |t| {
        t.set_ref("Lines")?;
        t.mouse_move("**/###lines")?;
        t.mouse_wheel(0.0, 1.0)?;
        t.yield_frames(once()?)?;
        t.mouse_wheel(0.0, -1.0)
    })?;
    engine.add_script_test("vndb", "a click on a card picks it", |t| {
        t.set_ref("Results")?;
        t.mouse_move("**/##v2")?;
        t.yield_frames(ScriptCount::new(2)?)?;
        t.mouse_click(MouseButton::Left)
    })?;
    engine.add_script_test("vndb", "hovering a card shows its details", |t| {
        t.set_ref("Results")?;
        t.mouse_move("**/##v1")?;
        t.yield_frames(ScriptCount::new(30)?)
    })?;
    engine.add_script_test("vndb", "hovering a cover shows it larger", |t| {
        t.set_ref("Results")?;
        // Inside the cover of the second card, in the right column.
        t.mouse_move_to_pos(400.0, 460.0)?;
        t.yield_frames(ScriptCount::new(2)?)
    })?;
    Ok(())
}

/// A context that neither reads nor writes `imgui.ini`, so window sizes
/// don't carry over between runs.
fn headless_context() -> Context {
    let mut context = Context::create();
    context
        .set_ini_filename(None::<std::path::PathBuf>)
        .expect("disable imgui.ini");
    // As niinii: tooltips show at once.
    context
        .style_mut()
        .set_hover_flags_for_tooltip_mouse(dear_imgui_rs::TooltipHoveredFlags::ALLOW_WHEN_DISABLED);
    context
}

#[test]
fn ui() {
    let mut context = headless_context();
    context
        .font_atlas()
        .try_claim_legacy_renderer()
        .expect("headless tests use the legacy font atlas")
        .build();

    let mut engine = TestEngine::create().expect("create test engine");
    engine.start(&mut context).expect("start test engine");
    engine.set_run_speed(RunSpeed::Fast).expect("set run speed");
    register(&mut engine).expect("register tests");
    context.prepare_frame(FramePrepareOptions::new([1280.0, 720.0], 1.0 / 60.0));

    log_events();
    let mut harness = Harness::new();
    let report = TestRunner::new(&mut engine)
        .frame_budget(NonZeroU64::new(2000).unwrap())
        .run_headless(&mut context, |ui, _frame| {
            harness.ui(ui);
            Ok::<_, Infallible>(RunnerControl::Continue)
        })
        .expect("run tests");
    let results: Vec<String> = report
        .tests()
        .iter()
        .map(|t| format!("{}/{}: {:?}", t.category(), t.name(), t.status()))
        .collect();
    assert_eq!(report.outcome(), RunOutcome::Passed, "{results:#?}");
    engine.shutdown().expect("shut down test engine");

    // Only the first scenario's key press: the second went to the text field.
    assert_eq!(harness.pressed, vec![Action::Translate]);
    assert!(!harness.settings.interface.stroke_text);
    assert!(harness.settings.translation.auto_translate);
    assert_eq!(harness.sample.limit, Some(7));
    assert_eq!(harness.sample.ratio, Some(0.5));
    assert!(harness.sample.flag);
    assert!(harness.sample.gated);
    let targets: Vec<_> = niinii::logging::records()
        .since(0)
        .map(|r| r.target)
        .collect();
    assert_eq!(targets, ["niinii::test"; 4]);
    let rows: Vec<String> = harness.log_view.rows().collect();
    assert!(
        rows.len() == 3
            && rows[0].ends_with("INFO  niinii::test: first")
            && rows[1] == format!("{:16}second", "")
            && rows[2].ends_with("INFO  niinii::test: outer: in span"),
        "{rows:#?}"
    );
    assert!(harness.lines_scroll > 0.0, "line list did not scroll");
    // A line picked past the first screenful, then one back and one forward.
    let picked = harness.shown.first().copied();
    assert!(picked.is_some_and(|idx| idx > 20), "picked {picked:?}");
    let picked = picked.unwrap();
    assert_eq!(harness.shown, vec![picked, picked - 1, picked]);
    assert!(
        harness.vns_clicked == ["v2"]
            && harness.vns_previewed == ["v2"]
            && harness.vn_tooltip_width > 380.0,
        "clicked {:?}, previewed {:?}, tooltip {} wide",
        harness.vns_clicked,
        harness.vns_previewed,
        harness.vn_tooltip_width
    );
    // Card text wraps within its column.
    assert!(
        harness.vn_clipped.is_empty(),
        "clipped columns {:?}",
        harness.vn_clipped
    );
    // At its minimum width, no window's content runs past its right edge.
    // In a context of its own, as these windows share titles with the scenarios'.
    drop(engine);
    drop(context);
    let mut context = headless_context();
    context
        .font_atlas()
        .try_claim_legacy_renderer()
        .expect("headless tests use the legacy font atlas")
        .build();
    let reflect = settings_view::reflect_session();
    let mut minimum = Minimum::new();
    // Content size is measured a frame after it is submitted.
    for _ in 0..3 {
        context.prepare_frame(FramePrepareOptions::new([1280.0, 720.0], 1.0 / 60.0));
        minimum.ui(context.frame(), &reflect);
        context.end_frame();
    }
    assert_eq!(minimum.widths.len(), 2);
    for (title, [content, inside]) in &minimum.widths {
        assert!(
            content <= inside,
            "{title}: content {content} wider than {inside}"
        );
    }

    // A window sized by `content_height` grows and shrinks with its content,
    // keeps the width it was given, and never shows a scrollbar on the way.
    let mut fitted = Vec::new();
    let mut scrollbar_frames = 0;
    for lines in [10, 3, 6] {
        for _ in 0..4 {
            context.prepare_frame(FramePrepareOptions::new([1280.0, 720.0], 1.0 / 60.0));
            let ui = context.frame();
            let fit = content_height(ui, "Fit");
            let height = fit.map(|fit| fit.height);
            let mut flags = WindowFlags::empty();
            flags.set(WindowFlags::NO_SCROLLBAR, fit.is_some_and(|fit| fit.fits));
            ui.window("Fit")
                .size([300.0, 500.0], Condition::FirstUseEver)
                .size_constraints(
                    [0.0, height.unwrap_or(0.0)],
                    [f32::MAX, height.unwrap_or(f32::MAX)],
                )
                .flags(flags)
                .build(|| {
                    for n in 0..lines {
                        ui.text(format!("line {n}"));
                    }
                });
            context.end_frame();
            let name = CString::new("Fit").unwrap();
            // SAFETY: a read of window state between frames, on the UI thread.
            if unsafe { (*sys::igFindWindowByName(name.as_ptr())).ScrollbarY } {
                scrollbar_frames += 1;
            }
        }
        let name = CString::new("Fit").unwrap();
        // SAFETY: a read of window state between frames, on the UI thread.
        let window = unsafe { &*sys::igFindWindowByName(name.as_ptr()) };
        let fit = window.ContentSize.y + 2.0 * window.WindowPadding.y + window.DecoOuterSizeY1;
        assert!(
            (window.Size.y - fit).abs() < 1.0,
            "{lines} lines: height {} for {fit}",
            window.Size.y
        );
        assert_eq!(window.Size.x, 300.0);
        fitted.push(window.Size.y);
    }
    assert!(fitted[0] > fitted[2] && fitted[2] > fitted[1], "{fitted:?}");
    assert_eq!(scrollbar_frames, 0, "frames with a scrollbar while fitting");
}

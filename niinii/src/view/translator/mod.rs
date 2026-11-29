use dear_imgui_reflect::ReflectSession;
pub mod chat;

use std::collections::HashMap;
use std::sync::Arc;

use dear_imgui_rs::*;
use openai::ModelId;

use crate::{
    gui::FontSize,
    settings::Settings,
    translator::{
        self, chat::ChatExchange, ChatHandle, ExchangeId, MsgId, Response, TranslateConfig,
    },
    view::{
        mixins::{ellipses, push_earlier_line_highlight, wrapped_field_height, Flow},
        panel::{Panel, Sizing, TextSize},
    },
};

pub const SIZING: Sizing = Sizing {
    default: None,
    min: TextSize::new(66.0, 14.0),
};

/// Owns the translator backend. Acts as both the controller (submit/cancel
/// translations) and the view; which exchange to show is up to the caller.
pub struct TranslatorWindow {
    handle: ChatHandle,
    /// Per-message edit buffers for the context editor, keyed by stable
    /// `MsgId`.
    buffers: HashMap<MsgId, String>,
    /// Most recently submitted exchange, cancelled when the next one starts.
    latest: Option<ExchangeId>,
}

impl TranslatorWindow {
    pub fn new(settings: &Settings) -> Self {
        Self {
            handle: translator::chat::spawn(settings),
            buffers: HashMap::new(),
            latest: None,
        }
    }

    /// Cancel any in-flight translation and submit a new one.
    pub fn translate(&mut self, settings: &Settings, text: String) -> ExchangeId {
        if let Some(prev) = self.latest {
            self.handle.cancel(prev);
        }
        let config = Arc::new(TranslateConfig::from_settings(settings));
        let id = self.handle.translate(text, config);
        self.latest = Some(id);
        id
    }

    /// Render the usage bar for an exchange.
    pub fn draw_usage(&self, ui: &Ui, id: ExchangeId) {
        let Some(ex) = self.handle.exchange(id) else {
            return;
        };
        if let Some(usage) = &ex.usage {
            ui.same_line();
            ui.text_disabled(usage_text(&ex.model, usage));
        }
    }

    /// Render an exchange's translation; `earlier_line` marks it as not
    /// belonging to the latest line.
    pub fn draw_exchange(&self, ui: &Ui, id: ExchangeId, earlier_line: bool) {
        if let Some(ex) = self.handle.exchange(id) {
            let _hl = earlier_line.then(|| push_earlier_line_highlight(ui));
            draw_exchange(ui, &ex);
        }
    }

    /// The translation so far (partial while streaming), or `None` if there
    /// is none to show.
    pub fn translation_text(&self, id: ExchangeId) -> Option<String> {
        let response = self.handle.exchange(id)?.response;
        Some(response.content().to_owned()).filter(|t| !t.is_empty())
    }

    /// Problems to report under the gloss: what went wrong with the
    /// exchange, and the backend's last error.
    pub fn notes(&self, id: Option<ExchangeId>) -> Vec<String> {
        let exchange = id
            .and_then(|id| self.handle.exchange(id))
            .and_then(|ex| ex.response.problem());
        let backend = self
            .handle
            .last_error()
            .map(|err| format!("translator: {err}"));
        exchange.into_iter().chain(backend).collect()
    }

    pub fn handle(&self) -> &ChatHandle {
        &self.handle
    }

    pub fn show(
        &mut self,
        panel: &mut Panel,
        ui: &Ui,
        reflect: &ReflectSession,
        settings: &mut Settings,
    ) {
        panel.show(ui, WindowFlags::MENU_BAR, || {
            chat::window(ui, reflect, settings, &self.handle, &mut self.buffers)
        });
    }
}

/// Render one exchange's assistant turn, streaming-aware.
pub(crate) fn draw_exchange(ui: &Ui, ex: &ChatExchange) {
    let _wrap_token = ui.push_text_wrap_pos(0.0);
    let reasoning = ex.response.reasoning();
    if !reasoning.is_empty() {
        if let Some(_node) = ui.tree_node_config("thinking").push() {
            ui.text_disabled(reasoning);
        }
    }
    TRANSLATION_SIZE.with(ui, || {
        let draw_list = ui.get_window_draw_list();
        let highlight = Some(StyleColor::TextSelectedBg);
        let mut flow = Flow::new(ui);
        flow.stroke_text(ui, &draw_list, ex.response.content(), 1.0, highlight);
        // Failures are reported with the other notes under the gloss.
        if let Response::Streaming { .. } = &ex.response {
            flow.stroke_text(ui, &draw_list, ellipses(ui), 1.0, highlight);
        }
    });
}

const TRANSLATION_SIZE: FontSize = FontSize::BODY.scaled(1.25);

/// One exchange's token usage. `cached_tokens` is shown so prompt-cache hits
/// (a key latency optimization) are visible.
fn usage_text(model: &ModelId, usage: &openai::chat::Usage) -> String {
    let cached = usage
        .prompt_tokens_details
        .as_ref()
        .map_or(0, |d| d.cached_tokens);
    let reasoning = usage
        .completion_tokens_details
        .as_ref()
        .map_or(0, |d| d.reasoning_tokens);
    format!(
        "{}: {} input ({cached} cached) + {} output ({reasoning} reasoning) = {}",
        model.as_ref(),
        usage.prompt_tokens,
        usage.completion_tokens,
        usage.total_tokens,
    )
}

/// Text the user can scroll and copy but not edit, as tall as its wrapped
/// contents up to `max_height`.
fn read_only_text(ui: &Ui, id: &str, text: &str, max_height: f32) {
    let height = wrapped_field_height(ui, text, max_height);
    let mut buf = text.to_owned();
    ui.input_text_multiline(id, &mut buf, [ui.content_region_avail()[0], height])
        .flags(InputTextMultilineFlags::WORD_WRAP)
        .read_only(true)
        .build();
}

/// An editable instruction or message, word-wrapped.
fn wrapped_editor(ui: &Ui, id: &str, text: &mut String, height: f32) -> bool {
    ui.input_text_multiline(id, text, [ui.content_region_avail()[0], height])
        .flags(InputTextMultilineFlags::WORD_WRAP)
        .build()
}

//! Translator runtime. The chat backend is a command/event/state store: commands
//! from the UI, events from adapter tasks, and immutable `ArcSwap` state
//! snapshots for wait-free reads.

pub mod chat;

use std::sync::Arc;

use openai::{ModelId, ReasoningEffort, ServiceTier, Verbosity};

use crate::settings::Settings;

pub use chat::{ChatHandle, ContextEdit, MsgId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExchangeId(pub u64);

/// Per-request parameters snapshotted from `Settings` when a translation is
/// submitted. The backend never reads `Settings` live.
#[derive(Clone, Debug)]
pub struct TranslateConfig {
    pub model: ModelId,
    pub system_prompt: String,
    /// Local context-buffer trim target/threshold.
    pub max_context_tokens: [u32; 2],
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub max_tokens: Option<u32>,
    pub presence_penalty: Option<f32>,
    pub service_tier: Option<ServiceTier>,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub verbosity: Option<Verbosity>,
    pub stream: bool,
}

impl TranslateConfig {
    pub fn from_settings(settings: &Settings) -> Self {
        let c = &settings.chat;
        Self {
            model: settings.translation.openai_model.clone(),
            system_prompt: c.system_prompt.clone(),
            max_context_tokens: c.max_context_tokens.0,
            temperature: c.temperature,
            top_p: c.top_p,
            max_tokens: c.max_tokens,
            presence_penalty: c.presence_penalty,
            service_tier: c.service_tier,
            reasoning_effort: c.reasoning_effort,
            verbosity: c.verbosity,
            stream: c.stream,
        }
    }
}

/// Assistant turn state.
#[derive(Clone, Debug)]
pub enum Response {
    Streaming {
        content: String,
        reasoning: String,
    },
    Completed {
        content: String,
        reasoning: String,
        /// Finish reason when the model stopped before finishing the reply.
        cut_short: Option<Arc<str>>,
    },
    Errored(Arc<str>),
    Cancelled,
}

impl Response {
    /// Text rendered for the assistant turn so far. Works during streaming and
    /// post-completion.
    pub fn content(&self) -> &str {
        match self {
            Response::Streaming { content, .. } | Response::Completed { content, .. } => content,
            Response::Errored(_) | Response::Cancelled => "",
        }
    }
    /// What went wrong with this exchange, if anything.
    pub fn problem(&self) -> Option<String> {
        match self {
            Response::Errored(err) => Some(format!("translation failed: {err}")),
            Response::Cancelled => Some("translation cancelled".to_owned()),
            Response::Completed {
                cut_short: Some(reason),
                ..
            } => Some(format!("response ended early: finish_reason={reason}")),
            Response::Streaming { .. } | Response::Completed { .. } => None,
        }
    }
    /// Reasoning trace/summary, if any. Not echoed back into context.
    pub fn reasoning(&self) -> &str {
        match self {
            Response::Streaming { reasoning, .. } | Response::Completed { reasoning, .. } => {
                reasoning
            }
            Response::Errored(_) | Response::Cancelled => "",
        }
    }
}

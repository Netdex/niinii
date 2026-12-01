//! Recent log events kept in memory for the in-app log window.

use std::{
    collections::VecDeque,
    fmt::{Debug, Write as _},
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use tracing::{
    field::{Field, Visit},
    Event, Level, Subscriber,
};
use tracing_subscriber::{
    filter::Targets,
    layer::{Context, Layer},
    registry::LookupSpan,
};

/// Events kept before the oldest are dropped.
pub const CAPACITY: usize = 5000;

/// Captured independently of `RUST_LOG`.
fn filter() -> Targets {
    Targets::new()
        .with_default(Level::INFO)
        .with_target("niinii", Level::DEBUG)
        .with_target("ichiran", Level::DEBUG)
        .with_target("openai", Level::DEBUG)
        .with_target("vndb", Level::DEBUG)
}

#[derive(Debug)]
pub struct Record {
    /// Position in the sequence of all captured events.
    pub seq: u64,
    /// Since the first captured event.
    pub elapsed: Duration,
    pub level: Level,
    pub target: &'static str,
    /// Enclosing span names, message and fields.
    pub text: String,
}

#[derive(Default)]
pub struct Records {
    records: VecDeque<Arc<Record>>,
    next_seq: u64,
}

impl Records {
    /// Records with `seq >= from`, oldest first.
    pub fn since(&self, from: u64) -> impl Iterator<Item = &Arc<Record>> {
        let skip = from.saturating_sub(self.first_seq()) as usize;
        self.records.iter().skip(skip)
    }

    /// The `seq` of the oldest record kept.
    pub fn first_seq(&self) -> u64 {
        self.records.front().map_or(self.next_seq, |r| r.seq)
    }

    /// The `seq` the next record will get.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    fn push(&mut self, elapsed: Duration, level: Level, target: &'static str, text: String) {
        if self.records.len() >= CAPACITY {
            self.records.pop_front();
        }
        self.records.push_back(Arc::new(Record {
            seq: self.next_seq,
            elapsed,
            level,
            target,
            text,
        }));
        self.next_seq += 1;
    }
}

struct Buffer {
    start: Instant,
    records: Mutex<Records>,
}

static BUFFER: LazyLock<Buffer> = LazyLock::new(|| Buffer {
    start: Instant::now(),
    records: Mutex::default(),
});

/// The captured events. Hold the guard briefly: events logged on the
/// holding thread block on it.
pub fn records() -> MutexGuard<'static, Records> {
    BUFFER
        .records
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Captures events into [`records`].
pub fn layer<S>() -> impl Layer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    Capture.with_filter(filter())
}

struct Capture;

impl<S> Layer<S> for Capture
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let mut text = String::new();
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope.from_root() {
                text.push_str(span.name());
                text.push_str(": ");
            }
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        text.push_str(&fields.message);
        text.push_str(&fields.rest);

        let metadata = event.metadata();
        let elapsed = BUFFER.start.elapsed();
        records().push(elapsed, *metadata.level(), metadata.target(), text);
    }
}

#[derive(Default)]
struct Fields {
    message: String,
    /// The other fields, each as ` name=value`.
    rest: String,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            self.record_debug(field, &value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        let _ = if field.name() == "message" {
            write!(self.message, "{value:?}")
        } else {
            write!(self.rest, " {}={value:?}", field.name())
        };
    }
}

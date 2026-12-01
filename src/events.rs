use serde::{Deserialize, Serialize};
use std::io::Write;
use std::sync::Mutex;
use std::time::Instant;

/// A pipeline stage that an event times.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Opening the document.
    Open,
    /// Extracting a surface's geometry.
    Extract,
    /// Repairing broken text.
    Repair,
    /// Measuring signals.
    Signals,
    /// Applying the policy.
    Decide,
    /// Rendering a surface to pixels.
    Render,
    /// Running OCR.
    Ocr,
    /// Normalizing into words and lines.
    Normalize,
    /// The whole surface, end to end.
    Surface,
    /// A stage defined by the caller.
    Other(String),
}

/// How long one stage took for one surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Document name.
    pub doc: String,
    /// Surface index, or [`DOCUMENT`] for document-level stages.
    pub surface: u32,
    /// The stage timed.
    pub stage: Stage,
    /// Elapsed milliseconds.
    pub ms: f64,
    /// Free-form note about the result.
    pub note: String,
}

/// Surface index used for events that belong to the whole document.
pub const DOCUMENT: u32 = u32::MAX;

/// Receives timing events.
pub trait Sink: Sync {
    /// Handles one event.
    fn emit(&self, e: Event);
}

/// A sink that drops every event.
pub struct Discard;

impl Sink for Discard {
    fn emit(&self, _: Event) {}
}

/// A sink that keeps events in memory.
#[derive(Default)]
pub struct Recorder(Mutex<Vec<Event>>);

impl Recorder {
    /// Returns and clears the events collected so far.
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Sink for Recorder {
    fn emit(&self, e: Event) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(e);
    }
}

/// A sink that writes one JSON object per line.
pub struct Jsonl<W: Write + Send>(Mutex<W>);

impl<W: Write + Send> Jsonl<W> {
    /// Wraps a writer.
    pub fn new(w: W) -> Self {
        Jsonl(Mutex::new(w))
    }
}

impl<W: Write + Send> Sink for Jsonl<W> {
    fn emit(&self, e: Event) {
        let mut w = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let _ = serde_json::to_writer(&mut *w, &e);
        let _ = w.write_all(b"\n");
        let _ = w.flush();
    }
}

/// A sink that calls a closure for each event.
pub struct Each<F: Fn(Event) + Sync>(pub F);

impl<F: Fn(Event) + Sync> Sink for Each<F> {
    fn emit(&self, e: Event) {
        (self.0)(e)
    }
}

/// Runs `f` and emits its duration.
pub fn timed<T>(sink: &dyn Sink, doc: &str, surface: u32, stage: Stage, f: impl FnOnce() -> T) -> T {
    timed_note(sink, doc, surface, stage, f, |_| String::new())
}

/// Runs `f` and emits its duration with a note derived from the result.
pub fn timed_note<T>(sink: &dyn Sink, doc: &str, surface: u32, stage: Stage, f: impl FnOnce() -> T, note: impl FnOnce(&T) -> String) -> T {
    let t = Instant::now();
    let out = f();
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    sink.emit(Event { doc: doc.to_string(), surface, stage, ms, note: note(&out) });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_returns_the_value_and_records_the_stage() {
        let r = Recorder::default();
        let v = timed_note(&r, "a.pdf", 3, Stage::Ocr, || 41 + 1, |v| format!("{v}"));
        assert_eq!(v, 42);
        let e = r.take();
        assert_eq!((e.len(), e[0].surface, e[0].stage.clone(), e[0].note.as_str()), (1, 3, Stage::Ocr, "42"));
        assert!(e[0].ms >= 0.0);
        let fixed = Event { ms: 1.5, ..e[0].clone() };
        let mut buf = Vec::new();
        Jsonl::new(&mut buf).emit(fixed.clone());
        let back: Event = serde_json::from_slice(&buf[..buf.len() - 1]).unwrap();
        assert_eq!(back, fixed);
        let other = serde_json::to_string(&Stage::Other("table".into())).unwrap();
        assert_eq!(other, r#"{"other":"table"}"#);
    }
}

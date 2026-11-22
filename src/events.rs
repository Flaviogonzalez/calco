//! Eventos: qué etapa corrió sobre qué superficie y cuánto tardó. Son la materia prima del
//! benchmark, del visor en vivo y de las consultas de un agente.
//!
//! Van aparte del [`crate::ir::Document`] a propósito: el documento tiene que dar los mismos
//! bytes en cada corrida, y un tiempo en milisegundos cambia siempre. El flujo decide qué hacer
//! con ellos: escribirlos como JSONL, mandarlos a un visor o ignorarlos ([`Discard`]).

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::sync::Mutex;
use std::time::Instant;

/// Las etapas que se cronometran. Un flujo puede usar [`Stage::Other`] para las suyas.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Abrir el documento.
    Open,
    /// Sacar la geometría de una superficie.
    Extract,
    /// Reparar fuentes (índices de glifo).
    Repair,
    /// Medir señales.
    Signals,
    /// Decidir la ruta.
    Decide,
    Render,
    Ocr,
    Normalize,
    /// Una superficie entera, de punta a punta.
    Surface,
    Other(String),
}

/// Un evento. `doc` es lo que el flujo use para identificar el documento (una ruta, un id).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub doc: String,
    /// La superficie, desde 0; las etapas de documento (abrir) usan `u32::MAX`.
    pub surface: u32,
    pub stage: Stage,
    pub ms: f64,
    /// Una etiqueta corta: la ruta elegida, el motivo de una falla, el modelo del OCR.
    pub note: String,
}

/// Superficie de las etapas que son del documento entero.
pub const DOCUMENT: u32 = u32::MAX;

/// A dónde van los eventos. Tiene que poder usarse desde varios hilos.
pub trait Sink: Sync {
    fn emit(&self, e: Event);
}

/// Los tira.
pub struct Discard;

impl Sink for Discard {
    fn emit(&self, _: Event) {}
}

/// Los guarda en memoria, en el orden en que llegan.
#[derive(Default)]
pub struct Recorder(Mutex<Vec<Event>>);

impl Recorder {
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Sink for Recorder {
    fn emit(&self, e: Event) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(e);
    }
}

/// Los escribe como JSON, uno por línea.
pub struct Jsonl<W: Write + Send>(Mutex<W>);

impl<W: Write + Send> Jsonl<W> {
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

/// Se lo pasa a una función: para un visor que además guarda, o para filtrar.
pub struct Each<F: Fn(Event) + Sync>(pub F);

impl<F: Fn(Event) + Sync> Sink for Each<F> {
    fn emit(&self, e: Event) {
        (self.0)(e)
    }
}

/// Corre `f`, emite cuánto tardó y devuelve su resultado.
pub fn timed<T>(sink: &dyn Sink, doc: &str, surface: u32, stage: Stage, f: impl FnOnce() -> T) -> T {
    timed_note(sink, doc, surface, stage, f, |_| String::new())
}

/// Como [`timed`], con una nota que sale del resultado.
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
        // Un tiempo exacto en binario: serde_json no garantiza la ida y vuelta de cualquier f64.
        let fixed = Event { ms: 1.5, ..e[0].clone() };
        let mut buf = Vec::new();
        Jsonl::new(&mut buf).emit(fixed.clone());
        let back: Event = serde_json::from_slice(&buf[..buf.len() - 1]).unwrap();
        assert_eq!(back, fixed);
        let other = serde_json::to_string(&Stage::Other("tabla".into())).unwrap();
        assert_eq!(other, r#"{"other":"tabla"}"#);
    }
}

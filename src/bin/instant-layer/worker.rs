//! `instant-layer worker`: un proceso que lee páginas para `serve`. pdfium serializa todo dentro
//! de un proceso, así que el servidor escala con procesos, no con hilos.
//!
//! Protocolo: una línea JSON por pedido en stdin ([`Task`]) y una por respuesta en stdout
//! ([`Done`]). Guarda abierto el último documento, porque las páginas de un documento suelen
//! llegar seguidas.

use crate::Setup;
use crate::args::Args;
use instant_layer::events::{Event, Recorder, Stage, timed};
use instant_layer::ir::{Failure, Reason, Surface};
use instant_layer::pdf::Doc;
use instant_layer::runner::Record;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub path: PathBuf,
    /// El nombre con el que se reporta.
    pub name: String,
    pub page: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Done {
    pub surface: Surface,
    pub record: Record,
    pub events: Vec<Event>,
}

pub fn main(args: &Args) -> Result<(), String> {
    let setup = Setup::new(args)?;
    let engine = setup.engine()?;
    let mut open: Option<(PathBuf, Doc)> = None;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let task: Task = serde_json::from_str(&line).map_err(|e| format!("pedido inválido: {e}"))?;
        let rec = Recorder::default();
        if open.as_ref().is_none_or(|(p, _)| *p != task.path) {
            open = None;
            let bytes = std::fs::read(&task.path).map_err(|e| e.to_string());
            if let Ok(b) = bytes
                && let Ok(d) = instant_layer::runner::open(engine.pdfium, &b, &task.name, &rec)
            {
                open = Some((task.path.clone(), d));
            }
        }
        let (surface, record) = match &open {
            Some((_, doc)) => {
                let g = timed(&rec, &task.name, task.page, Stage::Extract, || doc.geometry(task.page));
                engine.page(doc, &task.name, task.page, g, &rec)
            }
            None => {
                let f = Failure::new(Reason::BrokenFile, "el worker no pudo abrir el documento");
                let record = Record { doc: task.name.clone(), surface: task.page, action: instant_layer::rules::Action::Keep, rule: f.detail.clone(), outcome: "BrokenFile".into(), signals: Default::default(), quality: Default::default() };
                (Surface::missing(task.page, f, vec![]), record)
            }
        };
        let done = Done { surface, record, events: rec.take() };
        serde_json::to_writer(&mut out, &done).map_err(|e| e.to_string())?;
        out.write_all(b"\n").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

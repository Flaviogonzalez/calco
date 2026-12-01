use crate::Setup;
use crate::args::Args;
use calco::events::{Event, Recorder, Stage, timed};
use calco::ir::{Failure, Reason, Surface};
use calco::pdf::Doc;
use calco::runner::Record;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub path: PathBuf,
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
        let task: Task = serde_json::from_str(&line).map_err(|e| format!("invalid request: {e}"))?;
        let rec = Recorder::default();
        if open.as_ref().is_none_or(|(p, _)| *p != task.path) {
            open = None;
            let bytes = std::fs::read(&task.path).map_err(|e| e.to_string());
            if let Ok(b) = bytes
                && let Ok(d) = calco::runner::open(engine.pdfium, &b, &task.name, &rec)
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
                let f = Failure::new(Reason::BrokenFile, "the worker could not open the document");
                let record = Record {
                    doc: task.name.clone(),
                    surface: task.page,
                    action: calco::rules::Action::Keep,
                    rule: f.detail.clone(),
                    outcome: "BrokenFile".into(),
                    signals: Default::default(),
                    quality: Default::default(),
                };
                (Surface::missing(task.page, f, vec![]), record)
            }
        };
        let done = Done { surface, record, events: rec.take() };
        serde_json::to_writer(&mut out, &done).map_err(|e| e.to_string())?;
        out.write_all(b"\n").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

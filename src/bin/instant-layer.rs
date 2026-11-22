//! instant-layer run <ruta>... [--policy p.json] [--jobs N] [--format json|yaml|text]
//!
//! Lee PDFs (y los PDFs dentro de zips, y carpetas recorridas) con una política declarativa
//! ([`instant_layer::rules`]) y escribe un documento por archivo en stdout, en JSON por línea,
//! YAML o el texto de cada superficie. Sin `--policy`, la política genérica.

use instant_layer::helpers::{default_jobs, pdf_pages};
use instant_layer::ir::{Document, Failure, Outcome, Reason, Step, Surface, VERSION};
use instant_layer::lexicon::Lexicon;
use instant_layer::pdf::{Doc, Pdfium, collided_glyphs, gid};
use instant_layer::rules::{Action, Policy};
use instant_layer::tesseract::{self, Mode, Tesseract};
use instant_layer::{Kind, normalize, signals, sniff};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Json,
    Yaml,
    Text,
}

/// Lo que sale por cada archivo: siempre la ruta y el documento o por qué no hay.
#[derive(Serialize)]
struct Record {
    path: String,
    #[serde(flatten)]
    result: Read,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Read {
    Document { document: Document },
    Missing { reason: Reason, detail: String },
}

struct Ctx<'a> {
    pdfium: &'a Pdfium,
    ocr: Result<Tesseract, String>,
    policy: Policy,
    lexicon: Lexicon,
    jobs: usize,
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |name: &str| -> Option<String> {
        let i = args.iter().position(|a| a == name)?;
        args.remove(i);
        (i < args.len()).then(|| args.remove(i))
    };
    let policy = flag("--policy");
    let jobs = flag("--jobs").and_then(|j| j.parse().ok()).unwrap_or_else(default_jobs);
    let format = match flag("--format").as_deref() {
        None | Some("json") => Format::Json,
        Some("yaml") => Format::Yaml,
        Some("text") => Format::Text,
        Some(f) => return usage(&format!("formato desconocido: {f}")),
    };
    if args.first().map(String::as_str) != Some("run") || args.len() < 2 {
        return usage("");
    }
    let policy = match policy.map(|p| Policy::load(Path::new(&p))).transpose() {
        Ok(p) => p.unwrap_or_default(),
        Err(e) => return usage(&e),
    };
    let lexicon = if policy.lexicon.as_os_str().is_empty() {
        Lexicon::default()
    } else {
        match std::fs::read_to_string(&policy.lexicon) {
            Ok(t) => Lexicon::from_lines(&t),
            Err(e) => return usage(&format!("{}: {e}", policy.lexicon.display())),
        }
    };
    let pdfium = match Pdfium::load() {
        Ok(p) => p,
        Err(e) => return usage(&e.detail),
    };
    let ctx = Ctx { pdfium: &pdfium, ocr: Tesseract::discover("spa"), policy, lexicon, jobs };
    if let Err(e) = &ctx.ocr {
        eprintln!("aviso: sin OCR ({e}); las superficies que lo pidan quedan en cuarentena");
    }
    let mut files = Vec::new();
    for a in &args[1..] {
        walk(Path::new(a), &mut files);
    }
    for f in files {
        let path = f.display().to_string();
        match std::fs::read(&f) {
            Ok(bytes) => read(&ctx, path, &bytes, format),
            Err(e) => emit(Record { path, result: Read::Missing { reason: Reason::BrokenFile, detail: e.to_string() } }, format),
        }
    }
    ExitCode::SUCCESS
}

fn usage(error: &str) -> ExitCode {
    if !error.is_empty() {
        eprintln!("error: {error}");
    }
    eprintln!("uso: instant-layer run <ruta>... [--policy p.json] [--jobs N] [--format json|yaml|text]");
    ExitCode::FAILURE
}

fn walk(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        entries.sort();
        for e in entries {
            walk(&e, out);
        }
    } else {
        out.push(p.to_path_buf());
    }
}

/// Un archivo, por su contenido: un zip se abre y cada entrada se lee igual.
fn read(ctx: &Ctx, path: String, bytes: &[u8], format: Format) {
    let missing = |path, f: Failure| Record { path, result: Read::Missing { reason: f.reason, detail: f.detail } };
    match sniff(bytes) {
        Kind::Pdf => emit(
            match Doc::open(ctx.pdfium, bytes) {
                Ok(doc) => Record { result: Read::Document { document: pdf(ctx, &doc) }, path },
                Err(f) => missing(path, f),
            },
            format,
        ),
        Kind::Zip => match instant_layer::zip::entries(bytes) {
            Ok(entries) => {
                for (i, e) in entries.into_iter().enumerate() {
                    match e {
                        Ok(e) => read(ctx, format!("{path}::{}", e.name), &e.bytes, format),
                        Err(f) => emit(missing(format!("{path}::{i}"), f), format),
                    }
                }
            }
            Err(f) => emit(missing(path, f), format),
        },
        Kind::Unknown => {
            let magic: Vec<String> = bytes.iter().take(8).map(|b| format!("{b:02x}")).collect();
            emit(missing(path, Failure::new(Reason::Unrecognized, format!("magic bytes: {}", magic.join(" ")))), format)
        }
    }
}

/// Cada página: reparación (si la política la pide), señales, regla, estrategia, normalización.
fn pdf(ctx: &Ctx, doc: &Doc) -> Document {
    let surfaces = pdf_pages(doc, ctx.jobs, || (), |_, i, g| {
        let mut trace = vec![Step::new(doc.engine())];
        let mut g = match g {
            Ok(g) => g,
            Err(f) => return Surface::missing(i, f, trace),
        };
        if ctx.policy.repair && !ctx.lexicon.is_empty() {
            let r = gid::repair_mac(&mut g, &ctx.lexicon);
            if r.glyphs > 0 || !r.rejected.is_empty() {
                trace.push(r.step());
            }
        }
        let s = signals::measure(&g);
        let mut measures = s.to_map();
        measures.insert("collided_glyphs".into(), collided_glyphs(&g, doc.collided_fonts()) as f64);
        if !ctx.lexicon.is_empty() {
            let c = ctx.lexicon.coverage(&normalize::surface(&g));
            measures.insert("lexicon_words".into(), c.letter_words as f64);
            measures.insert("lexicon_ratio".into(), c.ratio());
        }
        let (action, step) = ctx.policy.decide(&measures);
        trace.push(step);
        let mode = match action {
            Action::Keep => return Surface::drawn(i, normalize::surface(&g), trace),
            Action::Quarantine => return Surface::missing(i, Failure::new(Reason::Quarantined, "la política no confía en la superficie"), trace),
            Action::Ocr => Mode::Add,
            Action::OcrReplace => Mode::Replace,
        };
        let ocr = match &ctx.ocr {
            Ok(o) => o,
            Err(e) => return Surface::missing(i, Failure::new(Reason::StrategyFailed, format!("sin OCR: {e}")), trace),
        };
        let read = doc.render(i, ocr.dpi()).and_then(|img| ocr.read_oriented(&img).map_err(|e| Failure::new(Reason::StrategyFailed, e)));
        match read {
            Ok(r) => {
                trace.push(r.step(ocr));
                tesseract::apply(&mut g, r.words, mode);
                Surface::drawn(i, normalize::surface(&g), trace)
            }
            Err(f) => Surface::missing(i, f, trace),
        }
    });
    Document { version: VERSION, info: doc.info().clone(), surfaces }
}

fn emit(r: Record, format: Format) {
    match format {
        Format::Json => println!("{}", serde_json::to_string(&r).expect("serializable")),
        Format::Yaml => print!("---\n{}", serde_yaml_ng::to_string(&r).expect("serializable")),
        Format::Text => {
            println!("=== {}", r.path);
            match r.result {
                Read::Missing { reason, detail } => println!("[{reason:?}] {detail}"),
                Read::Document { document } => {
                    for s in document.surfaces {
                        println!("--- página {}", s.index + 1);
                        match s.outcome {
                            Outcome::Drawn { normal } => println!("{}", normal.text()),
                            Outcome::Missing { reason, detail } => println!("[{reason:?}] {detail}"),
                        }
                    }
                }
            }
        }
    }
}

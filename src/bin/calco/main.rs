mod args;
mod bench;
mod bench_cmd;
mod http;
mod loadtest;
mod serve;
mod worker;

use args::Args;
use calco::events::{Discard, Jsonl, Sink};
use calco::ir::{Document, Failure, Outcome, Reason};
use calco::pdf::Pdfium;
use calco::runner::{self, Engine};
use calco::tesseract::Tesseract;
use calco::{Kind, sniff};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: calco (run | explain | lab | bench | serve | loadtest) ... (see README)";

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = raw.first().cloned() else { return fail(USAGE) };
    let args = Args::parse(&raw[1..]);
    let result = match cmd.as_str() {
        "run" => run(&args),
        "explain" => explain(&args),
        "lab" => lab(&args),
        "bench" => bench_cmd::main(&args),
        "serve" => serve::main(&args),
        "worker" => worker::main(&args),
        "loadtest" => loadtest::main(&args),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e),
    }
}

fn fail(e: &str) -> ExitCode {
    eprintln!("error: {e}");
    ExitCode::FAILURE
}

pub struct Setup {
    pub pdfium: Pdfium,
    pub policy_path: Option<PathBuf>,
    pub ocr_dpi: Option<u32>,
    pub denoise: calco::tesseract::Denoise,
}

impl Setup {
    pub fn new(args: &Args) -> Result<Self, String> {
        Ok(Setup {
            pdfium: Pdfium::load().map_err(|e| e.detail)?,
            policy_path: args.get("policy").map(PathBuf::from),
            ocr_dpi: args.usize("ocr-dpi").map(|d| d as u32),
            denoise: denoise(args)?,
        })
    }

    pub fn engine(&self) -> Result<Engine<'_>, String> {
        let (policy, lexicon) = Engine::load_policy(self.policy_path.as_deref()).map_err(|e| e.to_string())?;
        let ocr = Tesseract::discover(&policy.ocr_lang).map(|t| {
            let t = t.with_denoise(self.denoise);
            match self.ocr_dpi {
                Some(d) => t.with_dpi(d),
                None => t,
            }
        });
        if let Err(e) = &ocr {
            eprintln!("warning: no OCR ({e}); surfaces that need it stay unread");
        }
        Ok(Engine { pdfium: &self.pdfium, ocr, policy, lexicon })
    }

    pub fn policy_name(&self) -> String {
        self.policy_path.as_ref().map_or("generic".into(), |p| p.display().to_string())
    }
}

fn denoise(args: &Args) -> Result<calco::tesseract::Denoise, String> {
    use calco::tesseract::Denoise;
    Ok(match (args.has("denoise"), args.get("denoise")) {
        (false, _) | (true, Some("auto")) => Denoise::Auto,
        (true, None) | (true, Some("always")) => Denoise::Always,
        (true, Some("off")) => Denoise::Off,
        (true, Some(v)) => return Err(format!("--denoise {v}: expected auto, always or off")),
    })
}

pub fn events_sink(args: &Args) -> Result<Box<dyn Sink>, String> {
    Ok(match args.get("events") {
        Some(p) => Box::new(Jsonl::new(std::io::BufWriter::new(std::fs::File::create(p).map_err(|e| format!("{p}: {e}"))?))),
        None => Box::new(Discard),
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Json,
    Yaml,
    Text,
}

#[derive(Serialize)]
struct FileOut {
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

fn run(args: &Args) -> Result<(), String> {
    let format = match args.get("format") {
        None | Some("json") => Format::Json,
        Some("yaml") => Format::Yaml,
        Some("text") => Format::Text,
        Some(f) => return Err(format!("unknown format: {f}")),
    };
    if args.pos.is_empty() {
        return Err("run needs at least one path".into());
    }
    let setup = Setup::new(args)?;
    let engine = setup.engine()?;
    let jobs = args.usize("jobs").unwrap_or_else(calco::helpers::default_jobs);
    let sink = events_sink(args)?;
    let mut files = Vec::new();
    for a in &args.pos {
        walk(Path::new(a), &mut files);
    }
    for f in files {
        let path = f.display().to_string();
        match std::fs::read(&f) {
            Ok(bytes) => read(&engine, path, &bytes, format, jobs, sink.as_ref()),
            Err(e) => emit(FileOut { path, result: Read::Missing { reason: Reason::BrokenFile, detail: e.to_string() } }, format),
        }
    }
    Ok(())
}

pub fn walk(p: &Path, out: &mut Vec<PathBuf>) {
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

fn read(engine: &Engine, path: String, bytes: &[u8], format: Format, jobs: usize, sink: &dyn Sink) {
    let missing = |path, f: Failure| FileOut { path, result: Read::Missing { reason: f.reason, detail: f.detail } };
    match sniff(bytes) {
        Kind::Pdf => emit(
            match runner::open(engine.pdfium, bytes, &path, sink) {
                Ok(doc) => FileOut { result: Read::Document { document: engine.document(&doc, &path, jobs, sink).0 }, path },
                Err(f) => missing(path, f),
            },
            format,
        ),
        Kind::Zip => match calco::zip::entries(bytes) {
            Ok(entries) => {
                for (i, e) in entries.into_iter().enumerate() {
                    match e {
                        Ok(e) => read(engine, format!("{path}::{}", e.name), &e.bytes, format, jobs, sink),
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

fn emit(r: FileOut, format: Format) {
    match format {
        Format::Json => println!("{}", serde_json::to_string(&r).expect("serializable")),
        Format::Yaml => print!("---\n{}", serde_yaml_ng::to_string(&r).expect("serializable")),
        Format::Text => {
            println!("=== {}", r.path);
            match r.result {
                Read::Missing { reason, detail } => println!("[{reason:?}] {detail}"),
                Read::Document { document } => {
                    for s in document.surfaces {
                        println!("--- page {}", s.index + 1);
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

fn explain(args: &Args) -> Result<(), String> {
    let pdf = args.pos.first().ok_or("explain needs a PDF")?;
    let page = args.usize("page").ok_or("missing --page N (1-based)")?.checked_sub(1).ok_or("--page starts at 1")? as u32;
    let dpi = args.usize("dpi").unwrap_or(100) as u32;
    let out = PathBuf::from(args.get("out").unwrap_or("."));
    let setup = Setup::new(args)?;
    let engine = setup.engine()?;
    let bytes = std::fs::read(pdf).map_err(|e| format!("{pdf}: {e}"))?;
    let rec = calco::events::Recorder::default();
    let doc = runner::open(engine.pdfium, &bytes, pdf, &rec).map_err(|f| f.to_string())?;
    if page >= doc.pages() {
        return Err(format!("the document has {} pages", doc.pages()));
    }
    let g = calco::events::timed(&rec, pdf, page, calco::events::Stage::Extract, || doc.geometry(page));
    let (surface, record) = engine.page(&doc, pdf, page, g, &rec);
    let image = match &surface.outcome {
        Outcome::Drawn { normal } => {
            let img = calco::debug::overlay(&doc.render(page, dpi).map_err(|f| f.to_string())?, normal, dpi);
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let stem = Path::new(pdf).file_stem().map_or("page".into(), |s| s.to_string_lossy().into_owned());
            let path = out.join(format!("{stem}-p{}.png", page + 1));
            std::fs::write(&path, img.to_png()).map_err(|e| e.to_string())?;
            path.display().to_string()
        }
        Outcome::Missing { .. } => String::new(),
    };
    let text = match &surface.outcome {
        Outcome::Drawn { normal } => normal.text().chars().take(600).collect(),
        Outcome::Missing { reason, detail } => format!("[{reason:?}] {detail}"),
    };
    let speckle = match &engine.ocr {
        Ok(t) => doc.render(page, t.dpi()).map(|g| g.speckle()).unwrap_or(0.0),
        Err(_) => 0.0,
    };
    let report = serde_json::json!({
        "doc": pdf,
        "page": page + 1,
        "action": record.action,
        "rule": record.rule,
        "outcome": record.outcome,
        "signals": record.signals,
        "quality": record.quality,
        "speckle": speckle,
        "speckle_threshold": calco::tesseract::SPECKLE,
        "trace": surface.trace,
        "timings_ms": rec.take().into_iter().map(|e| (format!("{:?}", e.stage).to_lowercase(), e.ms)).collect::<Vec<_>>(),
        "overlay_png": image,
        "legend": "blue native, violet repaired, green OCR, red confidence < 0.6, yellow images",
        "text_start": text,
    });
    println!("{}", serde_json::to_string_pretty(&report).expect("serializable"));
    Ok(())
}

fn lab(args: &Args) -> Result<(), String> {
    let report = args.pos.first().ok_or("lab needs a bench run report")?;
    let r: crate::bench::Report =
        serde_json::from_str(&std::fs::read_to_string(report).map_err(|e| format!("{report}: {e}"))?).map_err(|e| e.to_string())?;
    let (policy, _) = Engine::load_policy(args.get("policy").map(Path::new)).map_err(|e| e.to_string())?;
    let changes = runner::lab(&policy, &r.records);
    for c in &changes {
        println!("{} p{}: {:?} ({}) → {:?} ({})", c.doc, c.surface + 1, c.from, c.from_rule, c.to, c.to_rule);
    }
    let acts = changes.iter().filter(|c| c.from != c.to).count();
    println!("of {} pages, {acts} would change action and {} only rule", r.records.len(), changes.len() - acts);
    Ok(())
}

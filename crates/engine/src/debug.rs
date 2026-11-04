//! `engine debug`: qué hizo el engine con cada documento y por qué, con las sondas del
//! crate `debugger`.
//!
//! Los objetivos pueden ser rutas (archivos o carpetas) o hashes (de un original o de un
//! documento). Una ruta que todavía no pasó por el engine se procesa primero, en el store (o
//! en uno temporal con `--dry-run`).

use crate::ingest::{self, Format};
use crate::pipeline;
use debugger::{Probes, Subject, documents_of, render};
use ir::{Document, Hash};
use std::collections::BTreeSet;
use std::io::Write;
use store::Store;

/// Cómo sale lo que encuentra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Agrupado por documento y página, para leer.
    Text,
    /// Un hallazgo JSON por línea.
    Json,
}

pub struct Options {
    pub pages: Option<BTreeSet<u32>>,
    pub probes: Probes,
    pub output: Output,
    /// Solo el resumen, en vez de cada hallazgo.
    pub summary: bool,
    /// Dónde escribir las imágenes de cada segmento y su `index.html`, si se pidieron.
    pub visual: Option<std::path::PathBuf>,
}

/// Píxeles por punto de las imágenes de `--visual` (144 ppp).
const VISUAL_SCALE: f32 = 2.0;

/// Las hojas de un PDF con pdfium; otro formato no se renderiza.
#[cfg(feature = "pdf")]
struct PdfRenderer<'a> {
    pages: adapter_pdf::PageRenderer<'a>,
}

#[cfg(feature = "pdf")]
impl debugger::visual::Renderer for PdfRenderer<'_> {
    fn render(&self, subject: &Subject, surface: u32, scale: f32) -> Result<debugger::visual::Raster, String> {
        let rgb = self.pages.render(subject.origin, || subject.store.get(&subject.origin).map_err(|e| e.to_string()), surface, scale)?;
        Ok(debugger::visual::Raster { width: rgb.width, height: rgb.height, pixels: rgb.pixels })
    }
}

#[cfg(not(feature = "pdf"))]
struct NoRenderer;

#[cfg(not(feature = "pdf"))]
impl debugger::visual::Renderer for NoRenderer {
    fn render(&self, _: &Subject, _: u32, _: f32) -> Result<debugger::visual::Raster, String> {
        Err("el engine se compiló sin PDF".into())
    }
}

/// Las imágenes anidadas de cada hoja de `docs` en `dir`, con su `index.html`.
fn visual(store: &Store, docs: &[Hash], opts: &Options, dir: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "pdf")]
    let lib = adapter_pdf::load_pdfium().map_err(|e| format!("pdfium: {e:?}"))?;
    #[cfg(feature = "pdf")]
    let renderer = PdfRenderer { pages: adapter_pdf::PageRenderer::new(&lib) };
    #[cfg(not(feature = "pdf"))]
    let renderer = NoRenderer;
    std::fs::create_dir_all(dir)?;
    let writer = debugger::visual::Writer { dir, renderer: &renderer, scale: VISUAL_SCALE };
    let mut sections = Vec::new();
    for h in docs {
        let subject = Subject::open(store, *h, opts.pages.clone())?;
        let findings = opts.probes.run(&subject);
        sections.push(writer.document(&subject, &findings)?);
    }
    let index = dir.join("index.html");
    std::fs::write(&index, debugger::visual::index(&sections))?;
    eprintln!("debug visual: {}", index.display());
    Ok(())
}

/// Los documentos de los objetivos; procesa antes las rutas que el store todavía no tiene. De
/// una ruta solo cuentan los documentos que Layout armó con `profile` (o que no pasaron por
/// Layout): con otro perfil, se procesa de nuevo.
pub fn resolve(store: &Store, targets: &[String], jobs: usize, profile: &str) -> Result<Vec<Hash>, Box<dyn std::error::Error>> {
    let mut docs: Vec<Hash> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    for t in targets {
        match t.parse::<Hash>() {
            Ok(h) if store.contains(&h) => {
                if store.get_json::<Document>(&h).is_ok() {
                    docs.push(h);
                } else {
                    docs.extend(documents_of(store, &h)?);
                }
            }
            _ => paths.extend(ingest::files(std::slice::from_ref(t))?),
        }
    }
    let origin_of = |p: &std::path::Path| std::fs::read(p).map(|b| Hash::of(&b));
    let with_profile = |origin: &Hash| -> std::io::Result<Vec<Hash>> {
        let docs = documents_of(store, origin)?;
        Ok(docs.into_iter().filter(|h| store.lineage(h).ok().and_then(|l| layout::Profile::of_reconstructor(&l.generated_by)).is_none_or(|p| p.name() == profile)).collect())
    };
    for p in &paths {
        if with_profile(&origin_of(p)?)?.is_empty() {
            pending.push(p.to_string_lossy().into_owned());
        }
    }
    if !pending.is_empty() {
        eprintln!("procesando {} archivos que el store no tenía", pending.len());
        pipeline::run(store, &pending, jobs, Format::Ready, false, profile)?;
    }
    for p in &paths {
        let found = with_profile(&origin_of(p)?)?;
        if found.is_empty() {
            eprintln!("  sin documento: {} (ver la cuarentena con `engine debug` sobre su hash)", p.display());
        }
        docs.extend(found);
    }
    let mut seen = BTreeSet::new();
    docs.retain(|h| seen.insert(h.to_string()));
    Ok(docs)
}

pub fn run(store: &Store, docs: &[Hash], opts: &Options) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(dir) = &opts.visual {
        return visual(store, docs, opts, dir);
    }
    let mut out = std::io::stdout().lock();
    let mut summary = render::Summary::default();
    for h in docs {
        let subject = Subject::open(store, *h, opts.pages.clone())?;
        let findings = opts.probes.run(&subject);
        summary.add(&subject, &findings);
        if opts.summary {
            continue;
        }
        let written = match opts.output {
            Output::Json => render::jsonl(&mut out, &findings),
            Output::Text => render::text(&mut out, &subject, &findings),
        };
        // Quien lee cortó la tubería (`| head`): no es un error.
        if let Err(e) = written {
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                return Ok(());
            }
            return Err(e.into());
        }
    }
    if opts.summary {
        match opts.output {
            Output::Json => writeln!(out, "{}", serde_json::to_string(&summary)?)?,
            Output::Text => summary.text(&mut out)?,
        }
    }
    Ok(())
}

/// El resumen de las sondas de siempre sobre unos documentos, para `run --debug`.
pub fn report(store: &Store, docs: &[Hash]) -> Result<(), Box<dyn std::error::Error>> {
    let probes = Probes::standard();
    let mut summary = render::Summary::default();
    for h in docs {
        let subject = Subject::open(store, *h, None)?;
        summary.add(&subject, &probes.run(&subject));
    }
    summary.text(&mut std::io::stderr().lock())?;
    Ok(())
}

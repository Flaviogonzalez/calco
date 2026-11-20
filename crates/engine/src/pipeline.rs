//! Pipeline: ingesta → router → adaptadores → normalización. Emite `back.ready` por stdout,
//! uno por documento. Lo no resuelto va a la cuarentena.
//!
//! El host es el único que toca el store entero: los adaptadores ven un `Ctx` (guardar y leer
//! por hash) y entregan el backend crudo ya guardado; acá se normaliza con `normalize`, igual
//! para todos los formatos.
//!
//! Acá se arma el registro, y es lo único que sabe qué tecnologías hay. Cada adaptador es una
//! feature del crate (`pdf`, `zip`; las dos por defecto). El paralelismo lo presta el `Ctx`:
//! el adaptador de PDF extrae las páginas en serie (pdfium serializa todas sus llamadas
//! detrás de un mutex global) y les corre las pasadas en el pool, con un OCR por hilo;
//! Tesseract es un proceso aparte y ahí está casi todo el tiempo. La normalización reparte
//! las superficies de cada documento de la misma forma.

use crate::ingest::{self, Emitter, Format};
use broker::Ctx;
use ir::{Back, BackReady, Hash, NormalRef, NormalSurface, Normalized, Reason, Surface, Unresolved};
use router::{Routed, Router};
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Instant;
use store::Store;

#[derive(Default)]
struct Summary {
    documents: usize,
    surfaces: usize,
    missing: usize,
    lines: usize,
    words: usize,
    passes: BTreeMap<String, usize>,
    quarantined: BTreeMap<String, usize>,
}

/// Un documento normalizado con sus superficies adentro: lo que sale con `--format json|yaml`.
#[derive(Serialize)]
pub struct Full {
    pub origin: Hash,
    pub back: Hash,
    pub surfaces: Vec<FullSurface>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FullSurface {
    Drawn(NormalSurface),
    Missing { reason: Reason },
}

/// El documento `n` con cada superficie leída del store.
pub fn full(store: &Store, n: &Normalized) -> std::io::Result<Full> {
    let mut surfaces = Vec::new();
    for s in &n.surfaces {
        surfaces.push(match s {
            NormalRef::Drawn { normal } => FullSurface::Drawn(store.get_json(normal)?),
            NormalRef::Missing { reason } => FullSurface::Missing { reason: reason.clone() },
        });
    }
    Ok(Full { origin: n.origin, back: n.back, surfaces })
}

struct Sink<'a> {
    store: &'a Store,
    out: Emitter,
    piped: bool,
    sum: Summary,
    started: Instant,
    ready: Vec<BackReady>,
}

impl Sink<'_> {
    fn quarantine(&mut self, u: &Unresolved) -> std::io::Result<()> {
        *self.sum.quarantined.entry(format!("{}/{}", u.stage, reason_name(&u.reason))).or_default() += 1;
        self.store.quarantine(u).map(|_| ())
    }

    fn take(&mut self, routed: Routed, ctx: &Ctx) -> std::io::Result<()> {
        match routed {
            Routed::Back { back } => {
                let b: Back = self.store.get_json(&back)?;
                for s in &b.surfaces {
                    if let Surface::Drawn { passes, .. } = s {
                        for p in passes {
                            *self.sum.passes.entry(p.pass.clone()).or_default() += 1;
                        }
                    }
                }
                let (normalized, doc) = normalize::document(back, ctx)?;
                let missing = doc.surfaces.iter().filter(|s| matches!(s, NormalRef::Missing { .. })).count() as u32;
                let d = BackReady { origin: doc.origin, back, normalized, surfaces: doc.surfaces.len() as u32, missing };
                // Se lee entero igual: el resumen cuenta líneas y palabras.
                let full = full(self.store, &doc)?;
                for s in &full.surfaces {
                    if let FullSurface::Drawn(n) = s {
                        self.sum.lines += n.lines.len();
                        self.sum.words += n.lines.iter().map(|l| l.words.len()).sum::<usize>();
                    }
                }
                self.sum.documents += 1;
                self.sum.surfaces += d.surfaces as usize;
                self.sum.missing += missing as usize;
                if self.sum.documents.is_multiple_of(50) {
                    eprintln!("  … {} documentos, {} superficies, {:.0?}", self.sum.documents, self.sum.surfaces, self.started.elapsed());
                }
                if self.piped {
                    self.piped = match self.out.format {
                        Format::Ready => self.out.emit(&d)?,
                        Format::Json | Format::Yaml => self.out.emit_document(&full)?,
                    };
                }
                self.ready.push(d);
            }
            Routed::Unresolved(u) => self.quarantine(&u)?,
        }
        Ok(())
    }
}

/// Procesa las rutas y devuelve los documentos que salieron. Con `emit`, además los escribe
/// por stdout en el formato dado.
pub fn run(store: &Store, paths: &[String], jobs: usize, format: Format, emit: bool) -> Result<Vec<BackReady>, Box<dyn std::error::Error>> {
    let started = Instant::now();
    let router = Router::new();

    #[cfg(feature = "pdf")]
    let lib = adapter_pdf::load_pdfium().map_err(|e| format!("no se pudo cargar pdfium ({e:?}); correr vendor/fetch-pdfium.sh o definir PDFIUM_LIB_DIR"))?;
    #[cfg(feature = "pdf")]
    let router = {
        let ocr = match adapter_pdf::TesseractConfig::discover("spa") {
            Ok(c) => {
                eprintln!("OCR: {} · {jobs} hilos", c.model());
                Some(c)
            }
            Err(e) => {
                eprintln!("OCR no disponible ({e}): las páginas sin texto van a cuarentena");
                None
            }
        };
        router.adapter(adapter_pdf::PdfAdapter::new(&lib, ocr))
    };
    #[cfg(feature = "zip")]
    let router = router.adapter(adapter_zip::ZipAdapter::new());
    eprintln!("adaptadores: {}", router.names().join(", "));

    let ctx = Ctx::new(jobs, store);
    let mut blobs = Vec::new();
    for f in ingest::files(paths)? {
        blobs.push(ingest::ingest_file(store, &f)?);
    }

    let mut sink = Sink { store, out: Emitter::stdout(format), piped: emit, sum: Summary::default(), started, ready: Vec::new() };
    let mut failure = None;
    let stats = router.run(blobs, &ctx, store, |routed| {
        if failure.is_none() {
            failure = sink.take(routed, &ctx).err();
        }
    });
    if let Some(e) = failure {
        return Err(e.into());
    }

    let sum = &sink.sum;
    eprintln!(
        "{} blobs ({} anidados, {} repetidos) → {} back.ready ({} superficies, {} sin dibujar, {} líneas, {} palabras) en {:.0?}",
        stats.blobs,
        stats.nested,
        stats.repeated,
        sum.documents,
        sum.surfaces,
        sum.missing,
        sum.lines,
        sum.words,
        started.elapsed()
    );
    for (k, n) in &sum.passes {
        eprintln!("  pasada {k}: {n} superficies");
    }
    for (k, n) in &sum.quarantined {
        eprintln!("  cuarentena {k}: {n}");
    }
    Ok(sink.ready)
}

fn reason_name(r: &Reason) -> String {
    match r {
        Reason::Other(s) => s.clone(),
        Reason::UnsupportedFormat(f) => format!("unsupported_format:{f}"),
        r => serde_json::to_value(r).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| format!("{r:?}")),
    }
}

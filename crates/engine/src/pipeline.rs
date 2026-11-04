//! Pipeline: ingesta → router → adaptadores → reconstructor → `front`. Emite `document.ready`
//! por stdout, uno por documento, con un bloque `gap` por cada parte que quedó en cuarentena.
//! Lo no resuelto va a la cuarentena.
//!
//! El host es el único que toca el store entero: los adaptadores y el reconstructor ven un
//! `Ctx` (guardar y leer por hash) y entregan el frontend por valor. Acá se termina (la
//! jerarquía y los estilos, con `front`, igual para todos los formatos), se guarda con su
//! linaje y se emite.
//!
//! Acá se arma el registro, y es lo único que sabe qué tecnologías hay. Cada adaptador es una
//! feature del crate (`pdf`, `docx`, `pandoc`, `zip`; todas por defecto), así que un binario
//! sin pdfium ni Tesseract es `--no-default-features --features docx`. El orden es la
//! prioridad: docx y pandoc antes que zip, porque un docx, un EPUB y un ODT también son zips.
//! El paralelismo lo presta el `Ctx`: el adaptador de PDF extrae las páginas en serie (pdfium serializa todas sus
//! llamadas detrás de un mutex global) y les corre las pasadas en el pool, con un OCR por
//! hilo; Tesseract es un proceso aparte y ahí está casi todo el tiempo. Layout reparte las
//! superficies de cada documento de la misma forma.

use crate::ingest::{self, Emitter, Format};
use broker::{Ctx, Reconstructor};
use front::{Declared, Front};
use ir::{Back, Document, DocumentReady, Hash, Lineage, Surface, Unresolved};
use layout::Reconstruct;
use router::{Routed, Router};
use std::collections::BTreeMap;
use std::time::Instant;
use store::Store;

#[derive(Default)]
struct Summary {
    documents: usize,
    surfaces: usize,
    gaps: usize,
    passes: BTreeMap<String, usize>,
    quarantined: BTreeMap<String, usize>,
    /// Documentos que no cumplen las reglas del contrato que el esquema no expresa.
    invalid: usize,
}

/// Lo que hace el engine con cada cosa que sale del router.
struct Sink<'a> {
    store: &'a Store,
    out: Emitter,
    piped: bool,
    sum: Summary,
    started: Instant,
    /// Los documentos que salieron, en orden.
    ready: Vec<DocumentReady>,
}

impl Sink<'_> {
    fn quarantine(&mut self, u: &Unresolved) -> std::io::Result<()> {
        *self.sum.quarantined.entry(format!("{}/{}", u.stage, reason_name(&u.reason))).or_default() += 1;
        self.store.quarantine(u).map(|_| ())
    }

    /// Termina un frontend, lo guarda con su linaje (`by` es quien lo produjo, `from` de qué
    /// salió: el blob original o el backend) y lo emite.
    fn emit(&mut self, front: &Front, doc: Document, declared: Declared, by: &str, from: Hash) -> std::io::Result<()> {
        let doc = front.finish(doc, declared);
        let tables = doc.blocks.iter().filter(|b| matches!(b, ir::Block::Table(_))).count();
        let gaps = doc.blocks.iter().filter(|b| matches!(b, ir::Block::Gap { .. })).count() as u32;
        let document = self.store.put_json(&doc, |h| Lineage {
            entity: h,
            generated_by: format!("{by} | {}", front.name()),
            derived_from: vec![from],
            provenance: Some(format!("{} bloques, {tables} tablas, {} notas, {} secciones", doc.blocks.len(), doc.notes.len(), doc.sections.len())),
        })?;
        let d = DocumentReady { origin: doc.origin, document, front_version: doc.front_version, gaps };
        self.ready.push(d.clone());
        self.sum.documents += 1;
        self.sum.gaps += d.gaps as usize;
        if self.sum.documents.is_multiple_of(50) {
            eprintln!("  … {} documentos, {} superficies, {:.0?}", self.sum.documents, self.sum.surfaces, self.started.elapsed());
        }
        // Lo que el esquema no puede validar (tramos que cubren su texto, columnas de las
        // celdas, estilos y notas que existen) se verifica en cada documento.
        let errs = doc.check();
        if let Some(first) = errs.first() {
            self.sum.invalid += 1;
            eprintln!("  ! {} no cumple el contrato: {first} (y {} más)", d.origin, errs.len() - 1);
        }
        if !self.piped {
            return Ok(());
        }
        self.piped = match self.out.format {
            Format::Ready => self.out.emit(&d)?,
            Format::Json | Format::Yaml => self.out.emit_document(&doc)?,
        };
        Ok(())
    }

    /// Lo que corrió sobre cada superficie, para el resumen.
    fn count(&mut self, back: &ir::Hash) -> std::io::Result<()> {
        let back: Back = self.store.get_json(back)?;
        self.sum.surfaces += back.surfaces.len();
        for s in &back.surfaces {
            if let Surface::Drawn { passes, .. } = s {
                for p in passes {
                    *self.sum.passes.entry(p.pass.clone()).or_default() += 1;
                }
            }
        }
        Ok(())
    }

    fn take(&mut self, routed: Routed, reconstruct: &Reconstruct, front: &Front, ctx: &Ctx) -> std::io::Result<()> {
        match routed {
            Routed::Back { back, toc } => {
                self.count(&back)?;
                for r in reconstruct.raise(back, ctx) {
                    match r {
                        Ok(doc) => self.emit(front, doc, Declared::Toc(toc.as_ref()), reconstruct.name(), back)?,
                        Err(u) => self.quarantine(&u)?,
                    }
                }
            }
            Routed::Front { document, declared, by } => {
                let origin = document.origin;
                self.emit(front, *document, Declared::Roles(&declared), &by, origin)?;
            }
            Routed::Unresolved(u) => self.quarantine(&u)?,
        }
        Ok(())
    }
}

/// Procesa las rutas y devuelve los documentos que salieron. Con `emit`, además los escribe
/// por stdout en el formato dado.
pub fn run(store: &Store, paths: &[String], jobs: usize, format: Format, emit: bool, profile: &str) -> Result<Vec<DocumentReady>, Box<dyn std::error::Error>> {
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
    #[cfg(feature = "docx")]
    let router = router.adapter(adapter_docx::DocxAdapter::new());
    // Antes que zip: con el binario, un EPUB o un ODT son de Pandoc.
    #[cfg(feature = "pandoc")]
    let router = router.adapter(adapter_pandoc::PandocAdapter::new());
    #[cfg(feature = "zip")]
    let router = router.adapter(adapter_zip::ZipAdapter::new());
    eprintln!("adaptadores: {}", router.names().join(", "));

    let reconstruct = Reconstruct::new(layout::Profile::named(profile).ok_or_else(|| format!("perfil desconocido: {profile}"))?);
    let front = Front::new();
    let ctx = Ctx::new(jobs, store);

    let mut blobs = Vec::new();
    for f in ingest::files(paths)? {
        blobs.push(ingest::ingest_file(store, &f)?);
    }

    let mut sink = Sink { store, out: Emitter::stdout(format), piped: emit, sum: Summary::default(), started, ready: Vec::new() };
    let mut failure = None;
    let stats = router.run(blobs, &ctx, store, |routed| {
        if failure.is_none() {
            failure = sink.take(routed, &reconstruct, &front, &ctx).err();
        }
    });
    if let Some(e) = failure {
        return Err(e.into());
    }

    let sum = &sink.sum;
    eprintln!(
        "{} blobs ({} anidados, {} repetidos) → {} document.ready ({} superficies, {} huecos) en {:.0?}",
        stats.blobs,
        stats.nested,
        stats.repeated,
        sum.documents,
        sum.surfaces,
        sum.gaps,
        started.elapsed()
    );
    for (k, n) in &sum.passes {
        eprintln!("  pasada {k}: {n} superficies");
    }
    for (k, n) in &sum.quarantined {
        eprintln!("  cuarentena {k}: {n}");
    }
    if sum.invalid > 0 {
        eprintln!("  {} documentos no cumplen el contrato", sum.invalid);
    }
    Ok(sink.ready)
}

fn reason_name(r: &ir::Reason) -> String {
    match r {
        ir::Reason::Other(s) => s.clone(),
        ir::Reason::UnsupportedFormat(f) => format!("unsupported_format:{f}"),
        r => serde_json::to_value(r).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| format!("{r:?}")),
    }
}

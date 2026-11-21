//! Adaptador de PDF: pdfium lleva un PDF a su backend, la geometría de cada página.
//!
//! Adentro corre lo que antes eran etapas: corta las revisiones incrementales (el documento
//! original vuelve al router como blob derivado; el completo solo sigue si sus revisiones
//! cambiaron la cantidad de páginas), extrae la geometría cruda de cada página y le corre las
//! pasadas. La página es la unidad de trabajo: la extracción va en serie, porque pdfium
//! serializa todas sus llamadas detrás de un mutex global, y las pasadas en paralelo con el
//! pool del `Ctx`. Hacia afuera sale un solo `Back` por documento, con una superficie por
//! página, `Missing` si esa página quedó en cuarentena.

mod extract;
mod fonts;
mod gid;
mod links;
#[doc(hidden)]
pub mod fixtures;
mod measure;
mod ocr;
pub mod passes;
mod render;
mod revisions;
mod toolchain;

pub use extract::{extract, extract_with_images};
pub use gid::repair as repair_glyph_indices;
pub use fonts::{CollidedFonts, FontMap, font_maps, font_maps_of};
pub use links::{Link, uri_links};
pub use measure::{Measures, measure};
pub use ocr::{PdfOcr, SharedDoc};
pub use passes::tesseract::TesseractConfig;
pub use render::{PageRenderer, Rgb};
pub use revisions::{Revisions, revisions};

use broker::{Adapted, Adapter, Ctx, Output};
use ir::{Back, BlobStored, Hash, Lineage, Reason, Surface, Unresolved};
use passes::{Pass, Passes, Registry, SurfaceJob};
use pdfium_render::prelude::*;
use std::path::PathBuf;

pub struct PdfAdapter<'a> {
    lib: &'a PdfiumLib,
    name: String,
    ocr: Option<TesseractConfig>,
}

impl<'a> PdfAdapter<'a> {
    /// Sin OCR, las páginas sin capa de texto quedan en cuarentena.
    pub fn new(lib: &'a PdfiumLib, ocr: Option<TesseractConfig>) -> Self {
        PdfAdapter { lib, name: stage_name("adapter-pdf", env!("CARGO_PKG_VERSION"), lib), ocr }
    }

    fn unresolved(&self, input: Hash, reason: Reason, detail: impl Into<String>) -> Unresolved {
        Unresolved::new("adapter-pdf", input, reason, detail)
    }

    /// Cada página: su geometría cruda guardada y lo que hay que corregirle. Una página que
    /// pdfium no puede leer queda `Missing`. `collided` son las fuentes del documento con el
    /// `ToUnicode` roto.
    fn extract(&self, origin: Hash, doc: &PdfDocument, collided: &CollidedFonts, links: &[Vec<Link>], ctx: &Ctx, out: &mut Output<Adapted>) -> (Vec<Option<Surface>>, Vec<SurfaceJob>) {
        let n = doc.pages().len() as usize;
        let mut surfaces = vec![None; n];
        let mut jobs = Vec::with_capacity(n);
        for (i, page) in doc.pages().iter().enumerate() {
            let fail = |reason, detail: String| self.unresolved(origin, reason, detail).on_surface(i as u32);
            let geometry = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| extract_with_images(&page, links.get(i).map_or(&[][..], Vec::as_slice)))) {
                Ok(Ok((mut g, pixels))) => {
                    // Cada imagen, con su linaje hasta el PDF.
                    for (k, png) in pixels {
                        let what = format!("imagen {} de la página {} de {origin}", k + 1, i + 1);
                        g.images[k].image = ctx.put(&png, |h| Lineage { entity: h, generated_by: self.name.clone(), derived_from: vec![origin], provenance: Some(what) }).ok();
                    }
                    g
                }
                Ok(Err(e)) => {
                    out.push(Err(fail(Reason::PageCorrupt, format!("{e:?}"))));
                    surfaces[i] = Some(Surface::Missing { reason: Reason::PageCorrupt });
                    continue;
                }
                Err(_) => {
                    out.push(Err(fail(Reason::PageCorrupt, "pánico al extraer".into())));
                    surfaces[i] = Some(Surface::Missing { reason: Reason::PageCorrupt });
                    continue;
                }
            };
            let m = measure(&geometry, collided);
            let raw = ctx.put_json(&geometry, |h| Lineage {
                entity: h,
                generated_by: self.name.clone(),
                derived_from: vec![origin],
                provenance: Some(format!("página {} de {origin}", i + 1)),
            });
            match raw {
                Ok(raw_geometry) => jobs.push(SurfaceJob { origin, surface: i as u32, raw_geometry, patterns: m.patterns(), measures: m.to_map() }),
                Err(e) => {
                    let reason = Reason::Other("store".into());
                    out.push(Err(fail(reason.clone(), e.to_string())));
                    surfaces[i] = Some(Surface::Missing { reason });
                }
            }
        }
        // El iterador de pdfium se corta en la primera página que no carga (un balance de 126
        // páginas daba 119): las que no entregó también son hojas, y quedan corruptas.
        for (i, s) in surfaces.iter_mut().enumerate().filter(|(_, s)| s.is_none()) {
            if !jobs.iter().any(|j| j.surface as usize == i) {
                out.push(Err(self.unresolved(origin, Reason::PageCorrupt, "pdfium no entregó la página").on_surface(i as u32)));
                *s = Some(Surface::Missing { reason: Reason::PageCorrupt });
            }
        }
        (surfaces, jobs)
    }

    fn registry<'s>(&'s self, doc: &'s SharedDoc<'a>) -> Registry<'s> {
        let r = Registry::standard(self.ocr.clone().map(|c| Box::new(PdfOcr::new(self.lib, doc, c)) as Box<dyn Pass + 's>));
        // Las fuentes sin Unicode útil, o con uno corrido, dibujan bien pero su texto es
        // basura: se lee la página.
        match &self.ocr {
            Some(c) => r.pass("unmapped_font", PdfOcr::replacing(self.lib, doc, c.clone())).pass("garbled_text", PdfOcr::replacing(self.lib, doc, c.clone())),
            None => r,
        }
    }
}

impl Adapter for PdfAdapter<'_> {
    fn name(&self) -> &str {
        &self.name
    }

    /// La especificación tolera basura antes del encabezado; los lectores buscan en el primer KB.
    /// Pero lo que empieza con la firma de otro contenedor es ese contenedor: un zip con un PDF
    /// guardado sin comprimir trae `%PDF-` a pocos bytes del principio, y es del de zip.
    fn claims(&self, bytes: &[u8]) -> bool {
        !OTHER_CONTAINERS.iter().any(|sig| bytes.starts_with(sig)) && header_at(bytes).is_some()
    }

    fn adapt(&self, input: &BlobStored, bytes: &[u8], ctx: &Ctx) -> Output<Adapted> {
        let origin = input.blob;
        let mut out = Vec::new();
        let revs = revisions(bytes);

        // Revisiones incrementales: el documento original vuelve como blob derivado.
        if revs.updates() > 0 {
            let what = format!("revisión 0 de {origin} ({} actualizaciones)", revs.updates());
            out.push(derived(ctx, &self.name, input, &bytes[..revs.ends[0]], what).map(Adapted::Nested));
        }

        let doc = match self.lib.pdfium.load_pdf_from_byte_slice(bytes, None) {
            Ok(d) => d,
            Err(e) => {
                let reason = match &e {
                    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => Reason::EncryptedWithoutKey,
                    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError | PdfiumInternalError::FileError) => Reason::BrokenXref,
                    _ => Reason::Other("pdfium".into()),
                };
                out.push(Err(self.unresolved(origin, reason, format!("{e:?}"))));
                return out;
            }
        };

        // Si hubo actualizaciones, se procesa el original (ya reinyectado arriba). El archivo
        // completo solo sigue si sus revisiones cambiaron la cantidad de páginas; una firma no
        // las cambia. Si el original no abre, sigue el completo.
        if revs.updates() > 0 {
            let full_pages = doc.pages().len();
            let original_pages = self.lib.pdfium.load_pdf_from_byte_slice(&bytes[..revs.ends[0]], None).map(|d| d.pages().len());
            if original_pages.is_ok_and(|n| n == full_pages) {
                return out;
            }
        }

        let about = describe(&doc, bytes, &revs);
        let info = info(&doc);
        // pdfium no da el código de carácter de cada glifo: el `ToUnicode` se lee con lopdf.
        // Y los vínculos de cada página, que pdfium no enumera bien con varios documentos abiertos.
        let lo = lopdf::Document::load_mem(bytes).ok();
        let collided = CollidedFonts::from_maps(&lo.as_ref().map(font_maps_of).unwrap_or_default());
        let links = lo.as_ref().map(uri_links).unwrap_or_default();
        drop(lo);
        let (mut surfaces, jobs) = self.extract(origin, &doc, &collided, &links, ctx, &mut out);
        drop(doc);

        // Las pasadas, una página por tarea; cada hilo con su propio registro (y su OCR), y un
        // solo documento abierto para todos los renders.
        let shared = SharedDoc::default();
        let passed = ctx.par_map(jobs, || Passes::new(self.registry(&shared)), |passes, job| (job.surface as usize, passes.run(job, ctx)));
        for (i, results) in passed {
            for r in results {
                match r {
                    Ok(s) => surfaces[i] = Some(s),
                    Err(u) => {
                        surfaces[i] = Some(Surface::Missing { reason: u.reason.clone() });
                        out.push(Err(u));
                    }
                }
            }
        }

        let surfaces: Vec<Surface> = surfaces.into_iter().map(|s| s.expect("cada página queda dibujada o en cuarentena")).collect();
        let geometries = surfaces.iter().filter_map(|s| match s {
            Surface::Drawn { geometry, .. } => Some(*geometry),
            Surface::Missing { .. } => None,
        });
        let derived_from = std::iter::once(origin).chain(geometries).collect();
        let back = Back { ir_version: ir::IR_VERSION, origin, surfaces, info };
        let stored = ctx.put_json(&back, |h| Lineage { entity: h, generated_by: self.name.clone(), derived_from, provenance: Some(about) });
        out.push(match stored {
            Ok(back) => Ok(Adapted::Back { back }),
            Err(e) => Err(self.unresolved(origin, Reason::Other("store".into()), e.to_string())),
        });
        out
    }
}

/// Un blob que sale de otro, con el linaje y la metadata opaca del padre.
fn derived(ctx: &Ctx, by: &str, parent: &BlobStored, bytes: &[u8], what: String) -> Result<BlobStored, Unresolved> {
    let blob = ctx
        .put(bytes, |h| Lineage { entity: h, generated_by: by.to_string(), derived_from: vec![parent.blob], provenance: Some(what.clone()) })
        .map_err(|e| Unresolved::new("adapter-pdf", parent.blob, Reason::Other("store".into()), e.to_string()))?;
    Ok(BlobStored { blob, size: bytes.len() as u64, declared_type: Some("pdf".into()), provenance: what, meta: parent.meta.clone(), parent: Some(parent.blob) })
}

/// El diccionario `Info`, tal como viene; la fecha, en ISO 8601 si se puede leer.
fn info(doc: &PdfDocument) -> ir::Info {
    let meta = doc.metadata();
    let tag = |t| meta.get(t).map(|m| m.value().trim().to_string()).filter(|s| !s.is_empty());
    ir::Info {
        title: tag(PdfDocumentMetadataTagType::Title),
        author: tag(PdfDocumentMetadataTagType::Author),
        subject: tag(PdfDocumentMetadataTagType::Subject),
        keywords: tag(PdfDocumentMetadataTagType::Keywords),
        created: tag(PdfDocumentMetadataTagType::CreationDate).map(|d| pdf_date(&d)),
    }
}

/// `D:20260831120000-03'00'` → `2026-08-31`; lo que no tiene esa forma queda igual.
fn pdf_date(d: &str) -> String {
    let digits: String = d.trim_start_matches("D:").chars().take_while(char::is_ascii_digit).collect();
    if digits.len() >= 8 { format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]) } else { d.to_string() }
}

/// Lo que se sabe del archivo, para el linaje del backend: versión, revisiones, firmas y la
/// cadena de herramientas (solo una etiqueta para agrupar, nunca para decidir).
fn describe(doc: &PdfDocument, bytes: &[u8], revs: &Revisions) -> String {
    let meta = doc.metadata();
    let tag = |t| meta.get(t).map(|m| m.value().trim().to_string()).filter(|s| !s.is_empty());
    let chain = toolchain::chain(bytes, tag(PdfDocumentMetadataTagType::Creator), tag(PdfDocumentMetadataTagType::Producer));
    let version = header_at(bytes).map(|at| header_version(&bytes[at..])).unwrap_or_default();
    format!(
        "PDF {version}, {} páginas, {} revisiones, {} firmas{}",
        doc.pages().len(),
        revs.updates(),
        doc.signatures().len(),
        if chain.is_empty() { String::new() } else { format!(", {}", chain.join(" → ")) }
    )
}

/// Firmas de contenedores que pueden llevar un PDF adentro sin comprimir: las de zip (entrada
/// local, zip vacío y zip partido).
const OTHER_CONTAINERS: [&[u8]; 3] = [b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"];

fn header_at(bytes: &[u8]) -> Option<usize> {
    find(&bytes[..bytes.len().min(1024)], b"%PDF-")
}

pub(crate) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// `%PDF-1.7` → `"1.7"`.
fn header_version(from_header: &[u8]) -> String {
    from_header[5..]
        .iter()
        .take_while(|b| b.is_ascii_digit() || **b == b'.')
        .map(|&b| b as char)
        .collect()
}

/// pdfium cargado, con su versión: la geometría depende de ella, así que va al linaje.
pub struct PdfiumLib {
    pub pdfium: Pdfium,
    /// `156.0.8076.0`, leída del archivo `VERSION` de pdfium-binaries; `desconocida` si no está.
    pub version: String,
}

/// Carga pdfium desde `$PDFIUM_LIB_DIR` o, por defecto, `vendor/pdfium/bin` del repo.
pub fn load_pdfium() -> Result<PdfiumLib, PdfiumError> {
    let dir = std::env::var_os("PDFIUM_LIB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium/bin"));
    let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&dir))?;
    let version = std::fs::read_to_string(dir.join("../VERSION")).map(|v| parse_version(&v)).unwrap_or_else(|_| "desconocida".into());
    Ok(PdfiumLib { pdfium: Pdfium::new(bindings), version })
}

/// Líneas `MAJOR=156`, `MINOR=0`, `BUILD=8076`, `PATCH=0` → `156.0.8076.0`.
fn parse_version(s: &str) -> String {
    let get = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(str::trim).unwrap_or("?");
    format!("{}.{}.{}.{}", get("MAJOR"), get("MINOR"), get("BUILD"), get("PATCH"))
}

/// Nombre para el linaje: `adapter-pdf@0.1.0+pdfium.156.0.8076.0`.
pub fn stage_name(stage: &str, crate_version: &str, lib: &PdfiumLib) -> String {
    format!("{stage}@{crate_version}+pdfium.{}", lib.version)
}

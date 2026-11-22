//! PDF con pdfium: abrir un documento, sacar la geometría de cada página, renderizarla, y lo
//! que pdfium no expone (los `ToUnicode` de las fuentes, los vínculos, las revisiones), con
//! lopdf.
//!
//! **Concurrencia.** pdfium tiene estado global y se corrompe si varias copias del mismo PDF se
//! renderizan intercaladas (ver `docs/experimentos/pdfium-espurio.md`). Por eso [`Doc`] abre el
//! documento una sola vez y lo guarda detrás de un lock: [`Doc::geometry`] y [`Doc::render`] se
//! pueden llamar desde varios hilos, y lo único que corre en paralelo es lo que se haga después
//! con el resultado (el OCR, por ejemplo).

mod extract;
#[doc(hidden)]
pub mod fixtures;
mod fonts;
pub mod gid;
mod links;
mod revisions;
mod toolchain;

pub use fonts::{CollidedFonts, FontMap, collided_glyphs, font_maps};
pub use revisions::{Revisions, revisions};

use crate::find;
use crate::image::Gray;
use crate::ir::{Failure, Geometry, Info, Reason};
use pdfium_render::prelude::*;
use std::path::PathBuf;
use std::sync::Mutex;

/// pdfium cargado, con su versión: la geometría depende de ella.
pub struct Pdfium {
    lib: pdfium_render::prelude::Pdfium,
    /// `156.0.8076.0`, leída del archivo `VERSION` de pdfium-binaries; `desconocida` si no está.
    pub version: String,
}

impl Pdfium {
    /// Carga pdfium desde `$PDFIUM_LIB_DIR` o, por defecto, `vendor/pdfium/bin` del repo. Se
    /// carga una sola vez por proceso.
    pub fn load() -> Result<Self, Failure> {
        let dir = std::env::var_os("PDFIUM_LIB_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium/bin"));
        Self::load_from(&dir)
    }

    pub fn load_from(dir: &std::path::Path) -> Result<Self, Failure> {
        let bindings = pdfium_render::prelude::Pdfium::bind_to_library(pdfium_render::prelude::Pdfium::pdfium_platform_library_name_at_path(dir))
            .map_err(|e| Failure::new(Reason::Unsupported, format!("no se pudo cargar pdfium desde {} ({e:?}); correr vendor/fetch-pdfium.sh o definir PDFIUM_LIB_DIR", dir.display())))?;
        let version = std::fs::read_to_string(dir.join("../VERSION")).map(|v| parse_version(&v)).unwrap_or_else(|_| "desconocida".into());
        Ok(Pdfium { lib: pdfium_render::prelude::Pdfium::new(bindings), version })
    }
}

/// Líneas `MAJOR=156`, `MINOR=0`, `BUILD=8076`, `PATCH=0` → `156.0.8076.0`.
fn parse_version(s: &str) -> String {
    let get = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(str::trim).unwrap_or("?");
    format!("{}.{}.{}.{}", get("MAJOR"), get("MINOR"), get("BUILD"), get("PATCH"))
}

/// Un PDF abierto.
pub struct Doc<'a> {
    pdfium: &'a Pdfium,
    doc: Mutex<PdfDocument<'a>>,
    pages: u32,
    info: Info,
    version: String,
    signatures: usize,
    revisions: Revisions,
    collided: CollidedFonts,
    links: Vec<Vec<links::Link>>,
}

impl<'a> Doc<'a> {
    /// Abre el documento tal como viene, con todas sus revisiones. Para leer el original de un
    /// PDF actualizado (firmado, por ejemplo), abrir [`Revisions::original`].
    pub fn open(pdfium: &'a Pdfium, bytes: &[u8]) -> Result<Self, Failure> {
        let doc = pdfium.lib.load_pdf_from_byte_vec(bytes.to_vec(), None).map_err(|e| {
            let reason = match &e {
                PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => Reason::Encrypted,
                PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError | PdfiumInternalError::FileError) => Reason::BrokenFile,
                _ => Reason::BrokenFile,
            };
            Failure::new(reason, format!("{e:?}"))
        })?;
        let meta = doc.metadata();
        let tag = |t| meta.get(t).map(|m| m.value().trim().to_string()).filter(|s| !s.is_empty());
        let info = Info {
            title: tag(PdfDocumentMetadataTagType::Title).unwrap_or_default(),
            author: tag(PdfDocumentMetadataTagType::Author).unwrap_or_default(),
            subject: tag(PdfDocumentMetadataTagType::Subject).unwrap_or_default(),
            keywords: tag(PdfDocumentMetadataTagType::Keywords).unwrap_or_default(),
            created: tag(PdfDocumentMetadataTagType::CreationDate).map(|d| pdf_date(&d)).unwrap_or_default(),
            producers: toolchain::chain(bytes, tag(PdfDocumentMetadataTagType::Creator), tag(PdfDocumentMetadataTagType::Producer)),
        };
        let pages = doc.pages().len() as u32;
        let signatures = doc.signatures().len() as usize;
        // pdfium no da el código de carácter de cada glifo: el `ToUnicode` se lee con lopdf.
        // Y los vínculos, que pdfium no enumera bien con varios documentos abiertos.
        let lo = lopdf::Document::load_mem(bytes).ok();
        let collided = CollidedFonts::from_maps(&lo.as_ref().map(fonts::font_maps_of).unwrap_or_default());
        let links = lo.as_ref().map(links::uri_links).unwrap_or_default();
        let version = header_at(bytes).map(|at| header_version(&bytes[at..])).unwrap_or_default();
        Ok(Doc { pdfium, doc: Mutex::new(doc), pages, info, version, signatures, revisions: revisions(bytes), collided, links })
    }

    /// Cantidad de páginas que declara el documento. Alguna puede no cargar: [`Doc::geometry`]
    /// lo dice con [`Reason::PageCorrupt`].
    pub fn pages(&self) -> u32 {
        self.pages
    }

    pub fn info(&self) -> &Info {
        &self.info
    }

    /// `1.7`, del encabezado.
    pub fn pdf_version(&self) -> &str {
        &self.version
    }

    pub fn signatures(&self) -> usize {
        self.signatures
    }

    pub fn revisions(&self) -> &Revisions {
        &self.revisions
    }

    /// Las fuentes del documento cuyo `ToUnicode` manda varios códigos al mismo carácter.
    pub fn collided_fonts(&self) -> &CollidedFonts {
        &self.collided
    }

    /// `pdfium 156.0.8076.0`, para la traza.
    pub fn engine(&self) -> String {
        format!("pdfium {}", self.pdfium.version)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PdfDocument<'a>> {
        self.doc.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// La geometría cruda de la página `i` (desde 0), tal como la entrega pdfium: el texto sin
    /// reparar ni medir.
    pub fn geometry(&self, i: u32) -> Result<Geometry, Failure> {
        let doc = self.lock();
        let corrupt = |d: String| Failure::new(Reason::PageCorrupt, d);
        let page = doc.pages().get(i as i32).map_err(|e| corrupt(format!("pdfium no entregó la página: {e:?}")))?;
        let links = self.links.get(i as usize).map_or(&[][..], Vec::as_slice);
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| extract::extract(&page, links))) {
            Ok(Ok(g)) => Ok(g),
            Ok(Err(e)) => Err(corrupt(format!("{e:?}"))),
            Err(_) => Err(corrupt("pánico al extraer".into())),
        }
    }

    /// La página `i` renderizada en grises a `dpi`, en el espacio de visualización (el mismo de
    /// la geometría).
    pub fn render(&self, i: u32, dpi: u32) -> Result<Gray, Failure> {
        let failed = |d: String| Failure::new(Reason::PageCorrupt, d);
        let doc = self.lock();
        let page = doc.pages().get(i as i32).map_err(|e| failed(format!("{e:?}")))?;
        // BGRA crudo y la conversión a grises afuera del lock: `as_rgba_bytes` reordena los
        // canales píxel por píxel dentro del mutex global de pdfium, que es el cuello de
        // botella. (Renderizar directo en `PdfBitmapFormat::Gray` devuelve la página en blanco.)
        let config = PdfRenderConfig::new().scale_page_by_factor(dpi as f32 / 72.0).set_format(PdfBitmapFormat::BGRA).render_form_data(true);
        let bitmap = page.render_with_config(&config).map_err(|e| failed(format!("{e:?}")))?;
        let (w, h) = (bitmap.width() as usize, bitmap.height() as usize);
        let raw = bitmap.as_raw_bytes();
        drop(bitmap);
        drop(page);
        drop(doc);
        // Cada fila puede venir con relleno al final (stride > 4 × ancho).
        let stride = raw.len().checked_div(h).unwrap_or(0);
        if stride < w * 4 {
            return Err(failed(format!("bitmap incompleto: {} bytes para {w}x{h}", raw.len())));
        }
        let mut pixels = Vec::with_capacity(w * h);
        for row in raw.chunks_exact(stride).take(h) {
            pixels.extend(row[..w * 4].chunks_exact(4).map(|p| ((p[2] as u32 * 299 + p[1] as u32 * 587 + p[0] as u32 * 114) / 1000) as u8));
        }
        Ok(Gray { width: w, height: h, pixels })
    }
}

/// `D:20260831120000-03'00'` → `2026-08-31`; lo que no tiene esa forma queda igual.
fn pdf_date(d: &str) -> String {
    let digits: String = d.trim_start_matches("D:").chars().take_while(char::is_ascii_digit).collect();
    if digits.len() >= 8 { format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]) } else { d.to_string() }
}

fn header_at(bytes: &[u8]) -> Option<usize> {
    find(&bytes[..bytes.len().min(1024)], b"%PDF-")
}

/// `%PDF-1.7` → `"1.7"`.
fn header_version(from_header: &[u8]) -> String {
    from_header[5..].iter().take_while(|b| b.is_ascii_digit() || **b == b'.').map(|&b| b as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_versions() {
        assert_eq!(pdf_date("D:20260831120000-03'00'"), "2026-08-31");
        assert_eq!(pdf_date("ayer"), "ayer");
        assert_eq!(header_version(b"%PDF-1.7\n%..."), "1.7");
        assert_eq!(parse_version("MAJOR=156\nMINOR=0\nBUILD=8076\nPATCH=0\n"), "156.0.8076.0");
    }
}

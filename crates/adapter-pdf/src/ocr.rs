//! La pasada de OCR para una página de PDF: se renderiza con pdfium en el espacio de
//! visualización (el mismo de la IR), en escala de grises, y Tesseract la lee.

use crate::PdfiumLib;
use broker::Ctx;
use ir::{Hash, Reason, SurfaceGeometry};
use crate::passes::tesseract::TesseractConfig;
use crate::passes::{Pass, SurfaceJob};
use pdfium_render::prelude::*;
use std::sync::Mutex;

/// El documento que se está leyendo, abierto una sola vez y compartido por todos los hilos de
/// OCR. pdfium se corrompe a escala si cada hilo abre su propia copia del mismo PDF (ver
/// `docs/experimentos/pdfium-espurio.md`): con un único documento abierto y el render bajo
/// este lock, pdfium trabaja como si hubiera un solo hilo y solo Tesseract corre en paralelo.
pub type SharedDoc<'a> = Mutex<Option<(Hash, PdfDocument<'a>)>>;

/// Una por hilo; el documento abierto es de todos.
pub struct PdfOcr<'s, 'a> {
    lib: &'a PdfiumLib,
    cfg: TesseractConfig,
    doc: &'s SharedDoc<'a>,
    /// En vez de sumar lo leído al texto nativo, lo reemplaza: para páginas cuyas fuentes no
    /// traen Unicode útil (`unmapped_font`), donde el texto nativo es basura.
    replace: bool,
}

impl<'s, 'a> PdfOcr<'s, 'a> {
    pub fn new(lib: &'a PdfiumLib, doc: &'s SharedDoc<'a>, cfg: TesseractConfig) -> Self {
        PdfOcr { lib, cfg, doc, replace: false }
    }

    /// La pasada que descarta el texto nativo y deja solo lo que lee el OCR.
    pub fn replacing(lib: &'a PdfiumLib, doc: &'s SharedDoc<'a>, cfg: TesseractConfig) -> Self {
        PdfOcr { lib, cfg, doc, replace: true }
    }

    /// La página renderizada en grises como PGM (P5), el formato más simple que lee Tesseract.
    fn render(&self, job: &SurfaceJob, ctx: &Ctx) -> Result<Vec<u8>, String> {
        let mut cache = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        if cache.as_ref().is_none_or(|(h, _)| *h != job.origin) {
            let bytes = ctx.get(&job.origin).map_err(|e| e.to_string())?;
            let doc = self.lib.pdfium.load_pdf_from_byte_vec(bytes, None).map_err(|e| format!("{e:?}"))?;
            *cache = Some((job.origin, doc));
        }
        let (_, doc) = cache.as_ref().unwrap();
        let p = doc.pages().get(job.surface as i32).map_err(|e| format!("{e:?}"))?;
        // BGRA crudo y la conversión a grises acá: `as_rgba_bytes` reordena los canales píxel
        // por píxel dentro del mutex global de pdfium, que es el cuello de botella. (Renderizar
        // directo en `PdfBitmapFormat::Gray` devuelve la página en blanco.)
        let config = PdfRenderConfig::new().scale_page_by_factor(self.cfg.dpi() as f32 / 72.0).set_format(PdfBitmapFormat::BGRA).render_form_data(true);
        let bitmap = p.render_with_config(&config).map_err(|e| format!("{e:?}"))?;
        let (w, h) = (bitmap.width() as usize, bitmap.height() as usize);
        let raw = bitmap.as_raw_bytes();
        drop(bitmap);
        drop(cache);
        // Cada fila puede venir con relleno al final (stride > 4 × ancho).
        let stride = raw.len().checked_div(h).unwrap_or(0);
        if stride < w * 4 {
            return Err(format!("bitmap incompleto: {} bytes para {w}x{h}", raw.len()));
        }
        let mut pgm = format!("P5\n{w} {h}\n255\n").into_bytes();
        pgm.reserve(w * h);
        for row in raw.chunks_exact(stride).take(h) {
            pgm.extend(row[..w * 4].chunks_exact(4).map(|p| ((p[2] as u32 * 299 + p[1] as u32 * 587 + p[0] as u32 * 114) / 1000) as u8));
        }
        Ok(pgm)
    }
}

impl Pass for PdfOcr<'_, '_> {
    fn name(&self) -> &str {
        if self.replace { "ocr-reemplazo" } else { "ocr" }
    }

    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn model(&self) -> Option<String> {
        Some(self.cfg.model().to_string())
    }

    fn apply(&self, job: &SurfaceJob, mut geometry: SurfaceGeometry, ctx: &Ctx) -> Result<SurfaceGeometry, (Reason, String)> {
        let other = |e: String| (Reason::Other("ocr".into()), e);
        let image = self.render(job, ctx).map_err(other)?;
        let read = self.cfg.read_oriented(image).map_err(other)?;
        // Si el texto estaba convertido en curvas, los tramos rectos de las letras quedaron
        // como trazos: los que caen dentro de un glifo reconocido son parte de él.
        geometry.strokes.retain(|s| !read.iter().any(|g| inside(&s.bbox, &g.bbox)));
        if self.replace {
            geometry.glyphs.clear();
        }
        geometry.glyphs.extend(read);
        Ok(geometry)
    }
}

/// La caja `a` cae dentro de `b`, con medio punto de holgura.
fn inside(a: &ir::BBox, b: &ir::BBox) -> bool {
    a.x0 >= b.x0 - 0.5 && a.x1 <= b.x1 + 0.5 && a.y0 >= b.y0 - 0.5 && a.y1 <= b.y1 + 0.5
}

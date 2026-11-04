//! Una página de PDF como imagen RGB, en el espacio de visualización (el mismo de la IR, en
//! puntos × `scale`): para ver lo que Layout leyó, no para leer.

use crate::PdfiumLib;
use ir::Hash;
use pdfium_render::prelude::*;
use std::cell::RefCell;

/// Una imagen RGB de 8 bits, fila por fila.
pub struct Rgb {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Guarda el último PDF abierto: las páginas de un documento se piden seguidas.
pub struct PageRenderer<'a> {
    lib: &'a PdfiumLib,
    doc: RefCell<Option<(Hash, PdfDocument<'a>)>>,
}

impl<'a> PageRenderer<'a> {
    pub fn new(lib: &'a PdfiumLib) -> Self {
        PageRenderer { lib, doc: RefCell::new(None) }
    }

    /// La página `surface` (desde 0) del PDF `origin`, cuyos bytes da `bytes` si hace falta
    /// abrirlo.
    pub fn render(&self, origin: Hash, bytes: impl FnOnce() -> Result<Vec<u8>, String>, surface: u32, scale: f32) -> Result<Rgb, String> {
        let mut cache = self.doc.borrow_mut();
        if cache.as_ref().is_none_or(|(h, _)| *h != origin) {
            let doc = self.lib.pdfium.load_pdf_from_byte_vec(bytes()?, None).map_err(|e| format!("{e:?}"))?;
            *cache = Some((origin, doc));
        }
        let (_, doc) = cache.as_ref().unwrap();
        let p = doc.pages().get(surface as i32).map_err(|e| format!("{e:?}"))?;
        // Cada fila puede venir con relleno al final. Aunque se pida BGRA, los bytes llegan
        // en orden RGBA (se ve en los colores: un naranja sale azul si se invierten).
        let config = PdfRenderConfig::new().scale_page_by_factor(scale).set_format(PdfBitmapFormat::BGRA).render_form_data(true);
        let bitmap = p.render_with_config(&config).map_err(|e| format!("{e:?}"))?;
        let (w, h) = (bitmap.width() as usize, bitmap.height() as usize);
        let raw = bitmap.as_raw_bytes();
        let stride = raw.len().checked_div(h).unwrap_or(0);
        if stride < w * 4 {
            return Err(format!("bitmap incompleto: {} bytes para {w}x{h}", raw.len()));
        }
        let mut pixels = Vec::with_capacity(w * h * 3);
        for row in raw.chunks_exact(stride).take(h) {
            pixels.extend(row[..w * 4].chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
        }
        Ok(Rgb { width: w as u32, height: h as u32, pixels })
    }
}

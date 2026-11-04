// IR geométrica v0 del spike: glifos, trazos e imágenes en coordenadas de página
// con origen arriba a la izquierda (y crece hacia abajo), en puntos.

use pdfium_render::prelude::*;
use serde::Serialize;

#[derive(Serialize)]
pub struct PageIr {
    pub width: f32,
    pub height: f32,
    pub text_objects: usize,
    pub glyphs: Vec<Glyph>,
    pub rules: Vec<Rule>,
    pub images: Vec<BBox>,
}

#[derive(Serialize, Clone, Copy, Debug)]
pub struct BBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Serialize)]
pub struct Glyph {
    pub ch: String,
    pub bbox: BBox,
    /// Origen del glifo (baseline), útil para agrupar líneas.
    pub origin: (f32, f32),
    pub size: f32,
    pub font: String,
    pub weight: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub render_mode: String,
    /// Índice del objeto de texto (≈ operador Tj/TJ) al que pertenece.
    pub object: Option<usize>,
    /// Espacio o salto que pdfium insertó por heurística; no está en el PDF.
    pub generated: bool,
}

#[derive(Serialize)]
pub struct Rule {
    pub bbox: BBox,
    pub horizontal: bool,
    pub stroked: bool,
}

pub fn extract(page: &PdfPage) -> PageIr {
    let height = page.height().value;
    let flip = |r: &PdfRect| BBox { x0: r.left().value, y0: height - r.top().value, x1: r.right().value, y1: height - r.bottom().value };

    let text = page.text().unwrap();
    let mut glyphs = Vec::new();
    let mut rules = Vec::new();
    let mut images = Vec::new();
    let mut text_objects = 0;

    // Recorre objetos de la página (y de form XObjects, un nivel) para trazos e imágenes,
    // y asigna a cada glifo el índice del objeto de texto que lo dibuja.
    let mut obj_of_char = std::collections::HashMap::new();
    let mut visit = |obj: &PdfPageObject, glyphs_obj: &mut std::collections::HashMap<usize, usize>| match obj {
        PdfPageObject::Text(t) => {
            let idx = text_objects;
            text_objects += 1;
            if let Ok(chars) = t.chars(&text) {
                for c in chars.iter() {
                    glyphs_obj.insert(c.index() as usize, idx);
                }
            }
        }
        PdfPageObject::Path(p) => {
            if let Ok(q) = p.bounds() {
                let b = flip(&q.to_rect());
                let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
                // Solo nos interesan rayas y bordes: algo fino en una dirección.
                if h <= 2.5 || w <= 2.5 {
                    rules.push(Rule { bbox: b, horizontal: h <= w, stroked: p.is_stroked().unwrap_or(false) });
                }
            }
        }
        PdfPageObject::Image(i) => {
            if let Ok(q) = i.bounds() {
                images.push(flip(&q.to_rect()));
            }
        }
        _ => {}
    };
    for obj in page.objects().iter() {
        if let PdfPageObject::XObjectForm(form) = &obj {
            for inner in form.iter() {
                visit(&inner, &mut obj_of_char);
            }
        } else {
            visit(&obj, &mut obj_of_char);
        }
    }

    for c in text.chars().iter() {
        let Some(ch) = c.unicode_string() else { continue };
        let Ok(r) = c.loose_bounds() else { continue };
        let (ox, oy) = c.origin().map(|(x, y)| (x.value, height - y.value)).unwrap_or((r.left().value, height - r.bottom().value));
        let weight = c.font_weight().map(|w| match w {
            PdfFontWeight::Weight100 => 100,
            PdfFontWeight::Weight200 => 200,
            PdfFontWeight::Weight300 => 300,
            PdfFontWeight::Weight400Normal => 400,
            PdfFontWeight::Weight500 => 500,
            PdfFontWeight::Weight600 => 600,
            PdfFontWeight::Weight700Bold => 700,
            PdfFontWeight::Weight800 => 800,
            PdfFontWeight::Weight900 => 900,
            PdfFontWeight::Custom(n) => n,
        });
        let font = c.font_name();
        glyphs.push(Glyph {
            bold: weight.is_some_and(|w| w >= 600) || font.to_lowercase().contains("bold"),
            italic: c.font_is_italic() || font.to_lowercase().contains("italic"),
            ch,
            bbox: flip(&r),
            origin: (ox, oy),
            size: c.scaled_font_size().value,
            font,
            weight,
            render_mode: c.render_mode().map(|m| format!("{m:?}")).unwrap_or_default(),
            object: obj_of_char.get(&(c.index() as usize)).copied(),
            generated: c.is_generated().unwrap_or(false),
        });
    }

    PageIr { width: page.width().value, height, text_objects, glyphs, rules, images }
}

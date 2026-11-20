//! Medidas de patrones sobre la geometría cruda. Son contadores baratos y ninguno
//! necesita entender el idioma. Los umbrales son provisorios: los calibra el observatorio.

use crate::fonts::CollidedFonts;
use ir::{SurfaceGeometry, RenderMode};
use std::collections::BTreeMap;

/// Páginas con menos glifos que esto se consideran sin texto.
const MIN_TEXT: usize = 20;
/// Proporción de la página cubierta por imágenes para considerarla un escaneo.
const SCAN_COVER: f64 = 0.5;
/// Una página sin texto con al menos estos trazos tiene el texto convertido en curvas: los
/// tramos rectos de las letras (la `i`, la `l`, los guiones) quedan como trazos. En el corpus
/// CNV, 78 de 1086 hojas de una muestra.
const OUTLINED_STROKES: usize = 40;
/// Una hoja sin ningún glifo dispara con menos: una imagen que cubre más de un cuarto (un
/// escaneo con márgenes: en la muestra, 14 hojas al 49,6%) o 10 trazos (una portada con el
/// título en curvas: 4 portadas de 15 a 36 trazos). Ver `docs/experimentos/disparo-ocr.md`.
const BLANK_SCAN_COVER: f64 = 0.25;
const BLANK_OUTLINED_STROKES: usize = 10;
/// Por debajo de esto, los objetos de texto dibujan glifos sueltos.
const LOOSE_CHARS_PER_OBJECT: f64 = 1.5;
const LOOSE_MIN_CHARS: usize = 50;
/// Proporción de glifos sin Unicode útil a partir de la cual la fuente no tiene mapeo.
const UNMAPPED_RATIO: f64 = 0.1;

#[derive(Debug, Clone, PartialEq)]
pub struct Measures {
    /// Glifos visibles: sin contar espacios, que no dicen nada de cómo se escribió la página.
    pub glyphs: usize,
    pub text_objects: usize,
    pub chars_per_object: f64,
    /// Glifos con `U+FFFD`, `NUL` o del área de uso privado.
    pub unmapped: usize,
    /// Glifos de fuentes cuyo `ToUnicode` manda varios códigos al mismo carácter. Todavía no
    /// activa un patrón: en el corpus son fuentes sintéticas de un OCR anterior, con texto que
    /// se lee pero con errores, y mandarlas a cuarentena perdería ese texto.
    pub collided: usize,
    pub invisible: usize,
    pub image_cover: f64,
    pub strokes: usize,
}

/// `collided` son las fuentes del documento con el `ToUnicode` roto (`font_maps`).
pub fn measure(g: &SurfaceGeometry, collided: &CollidedFonts) -> Measures {
    let visible: Vec<_> = g.glyphs.iter().filter(|x| !x.text.trim().is_empty()).collect();
    let glyphs = visible.len();
    let text_objects = g.text_objects as usize;
    let unmapped = visible
        .iter()
        .filter(|x| x.text.chars().any(|c| c == '\u{FFFD}' || c == '\0' || ('\u{E000}'..='\u{F8FF}').contains(&c)))
        .count();
    let collided = if collided.is_empty() { 0 } else { visible.iter().filter(|x| collided.contains(&x.font)).count() };
    let invisible = visible.iter().filter(|x| x.render_mode == RenderMode::Invisible).count();
    let area = (g.width * g.height) as f64;
    let covered: f64 = g.images.iter().map(|i| (i.bbox.width() * i.bbox.height()) as f64).sum();
    Measures {
        glyphs,
        text_objects,
        chars_per_object: if text_objects == 0 { 0.0 } else { glyphs as f64 / text_objects as f64 },
        unmapped,
        collided,
        invisible,
        image_cover: if area > 0.0 { (covered / area).clamp(0.0, 1.0) } else { 0.0 },
        strokes: g.strokes.len(),
    }
}

impl Measures {
    pub fn patterns(&self) -> Vec<String> {
        let mut p = Vec::new();
        let scanned = self.image_cover > SCAN_COVER;
        let outlined = self.strokes >= OUTLINED_STROKES;
        let blank_with_ink = self.glyphs == 0 && (self.image_cover > BLANK_SCAN_COVER || self.strokes >= BLANK_OUTLINED_STROKES);
        if self.glyphs < MIN_TEXT && (scanned || outlined) || blank_with_ink {
            p.push("no_text_layer");
        }
        if self.glyphs >= MIN_TEXT && scanned && self.invisible * 2 > self.glyphs {
            p.push("invisible_text_over_image");
        }
        if self.glyphs >= LOOSE_MIN_CHARS && self.chars_per_object < LOOSE_CHARS_PER_OBJECT {
            p.push("loose_glyphs");
        }
        if self.glyphs >= MIN_TEXT && self.unmapped as f64 > UNMAPPED_RATIO * self.glyphs as f64 {
            p.push("unmapped_font");
        }
        p.into_iter().map(String::from).collect()
    }

    pub fn to_map(&self) -> BTreeMap<String, f64> {
        BTreeMap::from([
            ("glyphs".into(), self.glyphs as f64),
            ("text_objects".into(), self.text_objects as f64),
            ("chars_per_object".into(), self.chars_per_object),
            ("unmapped".into(), self.unmapped as f64),
            ("collided".into(), self.collided as f64),
            ("invisible".into(), self.invisible as f64),
            ("image_cover".into(), self.image_cover),
            ("strokes".into(), self.strokes as f64),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{BBox, Glyph, ImageBox};

    fn glyph(text: &str, object: u32, mode: RenderMode) -> Glyph {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 5.0, y1: 10.0 };
        Glyph { text: text.into(), bbox, origin: (0.0, 10.0), size: 10.0, font: "F".into(), weight: None, italic: false, angle: 0.0, render_mode: mode, color: None, object: Some(object), confidence: None }
    }

    fn page(glyphs: Vec<Glyph>, image_cover: bool) -> SurfaceGeometry {
        let mut g = SurfaceGeometry::new(100.0, 100.0);
        g.text_objects = glyphs.iter().filter_map(|x| x.object).max().map_or(0, |m| m + 1);
        g.glyphs = glyphs;
        if image_cover {
            g.images.push(ImageBox { bbox: BBox { x0: 0.0, y0: 0.0, x1: 100.0, y1: 100.0 }, image: None });
        }
        g
    }

    #[test]
    fn scanned_page_without_text() {
        let m = measure(&page(vec![], true), &CollidedFonts::default());
        assert_eq!(m.image_cover, 1.0);
        assert_eq!(m.patterns(), vec!["no_text_layer"]);
    }

    #[test]
    fn text_drawn_as_outlines_has_no_text_layer() {
        let mut g = page(vec![], false);
        g.strokes = (0..60).map(|i| ir::Stroke { bbox: BBox { x0: i as f32, y0: 0.0, x1: i as f32 + 0.6, y1: 7.0 }, horizontal: false, filled: true, color: None }).collect();
        assert_eq!(measure(&g, &CollidedFonts::default()).patterns(), vec!["no_text_layer"]);
        // Un recuadro vacío no es texto.
        g.strokes.truncate(4);
        assert!(measure(&g, &CollidedFonts::default()).patterns().is_empty());
        // Una portada sin glifos con el título en curvas: pocos trazos alcanzan.
        g.strokes = (0..15).map(|i| ir::Stroke { bbox: BBox { x0: i as f32, y0: 0.0, x1: i as f32 + 0.6, y1: 7.0 }, horizontal: false, filled: true, color: None }).collect();
        assert_eq!(measure(&g, &CollidedFonts::default()).patterns(), vec!["no_text_layer"]);
        // Con algunos glifos, no: es una hoja con poco texto y una tabla vacía.
        let mut with_text = page((0..5).map(|i| glyph("a", i, RenderMode::Fill)).collect(), false);
        with_text.strokes = g.strokes.clone();
        assert!(measure(&with_text, &CollidedFonts::default()).patterns().is_empty());
    }

    #[test]
    fn a_scan_with_margins_has_no_text_layer() {
        let mut g = page(vec![], false);
        // 425 × 585 sobre una A4: el 49,6% de la hoja.
        g.width = 595.32;
        g.height = 841.92;
        g.images.push(ImageBox { bbox: BBox { x0: 85.05, y0: 70.85, x1: 510.25, y1: 655.5 }, image: None });
        assert_eq!(measure(&g, &CollidedFonts::default()).patterns(), vec!["no_text_layer"]);
    }

    #[test]
    fn one_glyph_per_object_is_loose() {
        let gs = (0..60).map(|i| glyph("a", i, RenderMode::Fill)).collect();
        assert_eq!(measure(&page(gs, false), &CollidedFonts::default()).patterns(), vec!["loose_glyphs"]);
    }

    #[test]
    fn words_per_object_are_clean() {
        let gs = (0..60).map(|i| glyph("a", i / 6, RenderMode::Fill)).collect();
        let m = measure(&page(gs, false), &CollidedFonts::default());
        assert_eq!((m.text_objects, m.chars_per_object), (10, 6.0));
        assert!(m.patterns().is_empty());
    }

    #[test]
    fn previous_ocr_is_invisible_text_over_image() {
        let gs = (0..40).map(|i| glyph("a", i / 8, RenderMode::Invisible)).collect();
        assert_eq!(measure(&page(gs, true), &CollidedFonts::default()).patterns(), vec!["invisible_text_over_image"]);
    }

    #[test]
    fn private_use_glyphs_mean_unmapped_font() {
        let mut gs: Vec<_> = (0..30).map(|i| glyph("a", i / 5, RenderMode::Fill)).collect();
        gs.extend((0..10).map(|i| glyph("\u{E001}", 10 + i, RenderMode::Fill)));
        assert_eq!(measure(&page(gs, false), &CollidedFonts::default()).patterns(), vec!["unmapped_font"]);
    }
}

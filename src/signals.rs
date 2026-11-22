//! Señales de una superficie: contadores y proporciones baratos. No deciden nada; son lo que
//! una política compara contra sus umbrales.
//!
//! No usan el idioma. La señal que depende del corpus (cuántas palabras conoce un léxico) está
//! en [`crate::lexicon`], porque el léxico lo pone quien usa la librería.

use crate::ir::{Geometry, Normal, RenderMode};
use crate::normalize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signals {
    /// Glifos visibles: sin contar espacios, que no dicen nada de cómo se escribió la página.
    pub glyphs: usize,
    pub text_objects: usize,
    /// Glifos por objeto de texto. Cerca de 1, cada glifo se dibuja suelto.
    pub chars_per_object: f64,
    /// Glifos con un carácter de control (sin contar tabulador, saltos y la marca U+0002 de
    /// guion de fin de línea que pone pdfium): casi siempre un índice de glifo en lugar de un
    /// carácter.
    pub control: usize,
    /// Glifos sin Unicode útil: `U+FFFD`, `NUL`, un carácter de control o del área de uso privado.
    pub unmapped: usize,
    /// Glifos en modo invisible (el OCR previo de un escaneo, o texto escondido).
    pub invisible: usize,
    /// Proporción de la superficie cubierta por imágenes, en [0, 1].
    pub image_cover: f64,
    pub strokes: usize,
    /// Palabras según [`normalize`], y cuántas no tienen ni letra ni dígito.
    pub words: usize,
    pub symbol_words: usize,
    /// Palabras de tres caracteres o más con alguna letra (las que un léxico puede juzgar).
    pub letter_words: usize,
}

/// Un carácter de control que no es tabulador, salto ni la marca de guion de pdfium.
pub fn is_control(c: char) -> bool {
    (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r' | '\u{2}')
}

fn is_unmapped(c: char) -> bool {
    c == '\u{FFFD}' || c == '\0' || is_control(c) || ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// Una palabra que un léxico puede juzgar: sin la puntuación de los bordes, en minúscula, de
/// tres caracteres o más y con alguna letra. `None` si no lo es.
pub fn letter_word(w: &str) -> Option<String> {
    let t = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    (t.chars().count() >= 3 && t.chars().any(char::is_alphabetic)).then_some(t)
}

/// Las señales de una geometría. Normaliza para contar palabras: si el flujo ya tiene la
/// superficie normalizada, [`measure_with`] evita hacerlo dos veces.
pub fn measure(g: &Geometry) -> Signals {
    measure_with(g, &normalize::surface(g))
}

/// Las señales de una geometría con su superficie normalizada `n` (la de esa misma geometría).
pub fn measure_with(g: &Geometry, n: &Normal) -> Signals {
    let visible: Vec<_> = g.glyphs.iter().filter(|x| !x.text.trim().is_empty()).collect();
    let glyphs = visible.len();
    let text_objects = g.text_objects as usize;
    let area = (g.width * g.height) as f64;
    let covered: f64 = g.images.iter().map(|i| i.bbox.area() as f64).sum();
    let words: Vec<&str> = n.words().map(|w| w.text.as_str()).collect();
    Signals {
        glyphs,
        text_objects,
        chars_per_object: if text_objects == 0 { 0.0 } else { glyphs as f64 / text_objects as f64 },
        control: visible.iter().filter(|x| x.text.chars().any(is_control)).count(),
        unmapped: visible.iter().filter(|x| x.text.chars().any(is_unmapped)).count(),
        invisible: visible.iter().filter(|x| x.render_mode == RenderMode::Invisible).count(),
        image_cover: if area > 0.0 { (covered / area).clamp(0.0, 1.0) } else { 0.0 },
        strokes: g.strokes.len(),
        words: words.len(),
        symbol_words: words.iter().filter(|w| !w.chars().any(char::is_alphanumeric)).count(),
        letter_words: words.iter().filter(|w| letter_word(w).is_some()).count(),
    }
}

impl Signals {
    /// Proporción de glifos sin Unicode útil, en [0, 1].
    pub fn unmapped_ratio(&self) -> f64 {
        ratio(self.unmapped, self.glyphs)
    }

    /// Proporción de glifos con caracteres de control, en [0, 1].
    pub fn control_ratio(&self) -> f64 {
        ratio(self.control, self.glyphs)
    }

    /// Proporción de palabras sin letra ni dígito, en [0, 1].
    pub fn symbol_ratio(&self) -> f64 {
        ratio(self.symbol_words, self.words)
    }

    /// Las señales por nombre, para la traza o para una política declarativa. Incluye las
    /// proporciones derivadas.
    pub fn to_map(&self) -> BTreeMap<String, f64> {
        BTreeMap::from([
            ("glyphs".into(), self.glyphs as f64),
            ("text_objects".into(), self.text_objects as f64),
            ("chars_per_object".into(), self.chars_per_object),
            ("control".into(), self.control as f64),
            ("control_ratio".into(), self.control_ratio()),
            ("unmapped".into(), self.unmapped as f64),
            ("unmapped_ratio".into(), self.unmapped_ratio()),
            ("invisible".into(), self.invisible as f64),
            ("image_cover".into(), self.image_cover),
            ("strokes".into(), self.strokes as f64),
            ("words".into(), self.words as f64),
            ("symbol_words".into(), self.symbol_words as f64),
            ("symbol_ratio".into(), self.symbol_ratio()),
            ("letter_words".into(), self.letter_words as f64),
            ("letter_ratio".into(), ratio(self.letter_words, self.words)),
        ])
    }
}

fn ratio(a: usize, b: usize) -> f64 {
    if b == 0 { 0.0 } else { a as f64 / b as f64 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BBox, Glyph, ImageBox, Source, BLACK};

    fn glyph(text: &str, x: f32, mode: RenderMode) -> Glyph {
        let bbox = BBox { x0: x * 6.0, y0: 0.0, x1: x * 6.0 + 5.0, y1: 10.0 };
        Glyph { text: text.into(), bbox, origin: (bbox.x0, 10.0), size: 10.0, font: "F".into(), bold: false, italic: false, angle: 0.0, render_mode: mode, color: BLACK, source: Source::Native, confidence: 1.0 }
    }

    fn page(glyphs: Vec<Glyph>, objects: u32, scanned: bool) -> Geometry {
        let mut g = Geometry::new(100.0, 100.0);
        g.text_objects = objects;
        g.glyphs = glyphs;
        if scanned {
            g.images.push(ImageBox { bbox: BBox { x0: 0.0, y0: 0.0, x1: 100.0, y1: 50.0 } });
        }
        g
    }

    #[test]
    fn counts_and_ratios() {
        let mut gs: Vec<_> = (0..30).map(|i| glyph("a", i as f32, RenderMode::Fill)).collect();
        gs.extend((0..6).map(|i| glyph("\u{E001}", 40.0 + i as f32, RenderMode::Fill)));
        gs.extend((0..4).map(|i| glyph("\u{3}", 50.0 + i as f32, RenderMode::Invisible)));
        gs.push(glyph(" ", 60.0, RenderMode::Fill));
        let s = measure(&page(gs, 10, true));
        assert_eq!((s.glyphs, s.text_objects, s.control, s.unmapped, s.invisible), (40, 10, 4, 10, 4));
        assert_eq!(s.chars_per_object, 4.0);
        assert_eq!(s.unmapped_ratio(), 0.25);
        assert_eq!(s.control_ratio(), 0.1);
        assert_eq!(s.image_cover, 0.5);
    }

    #[test]
    fn the_hyphen_mark_of_pdfium_is_not_a_control_glyph() {
        assert!(!is_control('\u{2}'));
        assert!(is_control('\u{3}'));
        assert!(!is_control('\n'));
    }

    #[test]
    fn letter_words_are_what_a_lexicon_can_judge() {
        assert_eq!(letter_word("(Activo:").as_deref(), Some("activo"));
        assert_eq!(letter_word("de"), None, "muy corta");
        assert_eq!(letter_word("1.234"), None, "sin letras");
        // Tres caracteres con alguna letra cuentan aunque haya un símbolo: el léxico no la
        // conoce, y eso es lo que delata la basura de una fuente corrida.
        assert_eq!(letter_word("i&j").as_deref(), Some("i&j"));
    }
}

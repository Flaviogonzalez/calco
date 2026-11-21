//! Medidas de patrones sobre la geometría cruda. Son contadores baratos; el único que
//! entiende el idioma es el léxico, que separa el texto legible del que una fuente con el
//! `ToUnicode` corrido convierte en basura. Los umbrales son provisorios: los calibra el
//! observatorio.

use crate::fonts::CollidedFonts;
use ir::{SurfaceGeometry, RenderMode};
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

/// Las 3000 palabras en más documentos de 40 carpetas del corpus CNV (`lab/examples/ilegible.rs`).
pub(crate) static LEXICON: LazyLock<HashSet<&'static str>> = LazyLock::new(|| include_str!("../data/lexico.txt").lines().collect());
/// Palabras con letras necesarias para juzgar si la hoja se lee.
const LEXICAL_MIN_WORDS: usize = 30;
/// Por debajo de esta proporción de palabras del léxico, el texto es basura. En 40 carpetas
/// hay 150 hojas por debajo del 10% y ninguna entre 10% y 20%; en 15 carpetas que no
/// aportaron al léxico, la hoja legible más baja tiene 17,9%. Ver
/// `docs/experimentos/texto-ilegible.md`.
const LEXICAL_RATIO: f64 = 0.1;
/// La otra cara de la misma basura: una fuente que manda las letras a símbolos deja palabras
/// como `i&j` o `0c#q`, que no tienen tres letras y el léxico no ve. Una hoja con al menos
/// `SYMBOL_MIN_WORDS` palabras, la mitad sin letra ni dígito y menos del 10% con letras es
/// basura. Las tablas legítimas llenas de `$` y `-` llegan a 55% de símbolos pero conservan
/// más del 17% de palabras con letras.
const SYMBOL_MIN_WORDS: usize = 50;
const SYMBOL_RATIO: f64 = 0.5;
const SYMBOL_LETTER_RATIO: f64 = 0.1;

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
    /// Glifos con `U+FFFD`, `NUL`, un carácter de control o del área de uso privado. Los de
    /// control son índices de glifo que `gid::repair` no supo decodificar.
    pub unmapped: usize,
    /// Glifos de fuentes cuyo `ToUnicode` manda varios códigos al mismo carácter. Todavía no
    /// activa un patrón: en el corpus son fuentes sintéticas de un OCR anterior, con texto que
    /// se lee pero con errores, y mandarlas a cuarentena perdería ese texto.
    pub collided: usize,
    pub invisible: usize,
    pub image_cover: f64,
    pub strokes: usize,
    /// Palabras de la hoja según `normalize`, y cuántas no tienen letra ni dígito.
    pub words: usize,
    pub symbol_words: usize,
    /// Palabras de tres caracteres o más con alguna letra, y cuántas están en el léxico.
    pub letter_words: usize,
    pub lexical: usize,
}

/// `collided` son las fuentes del documento con el `ToUnicode` roto (`font_maps`).
pub fn measure(g: &SurfaceGeometry, collided: &CollidedFonts) -> Measures {
    let visible: Vec<_> = g.glyphs.iter().filter(|x| !x.text.trim().is_empty()).collect();
    let glyphs = visible.len();
    let text_objects = g.text_objects as usize;
    let unmapped = visible
        .iter()
        .filter(|x| x.text.chars().any(|c| c == '\u{FFFD}' || c == '\0' || crate::gid::is_control(c) || ('\u{E000}'..='\u{F8FF}').contains(&c)))
        .count();
    let collided = if collided.is_empty() { 0 } else { visible.iter().filter(|x| collided.contains(&x.font)).count() };
    let invisible = visible.iter().filter(|x| x.render_mode == RenderMode::Invisible).count();
    let area = (g.width * g.height) as f64;
    let covered: f64 = g.images.iter().map(|i| (i.bbox.width() * i.bbox.height()) as f64).sum();
    let Words { words, symbol_words, letter_words, lexical } = lexical_words(g, glyphs);
    Measures {
        glyphs,
        text_objects,
        chars_per_object: if text_objects == 0 { 0.0 } else { glyphs as f64 / text_objects as f64 },
        unmapped,
        collided,
        invisible,
        image_cover: if area > 0.0 { (covered / area).clamp(0.0, 1.0) } else { 0.0 },
        strokes: g.strokes.len(),
        words,
        symbol_words,
        letter_words,
        lexical,
    }
}

#[derive(Default)]
struct Words {
    words: usize,
    symbol_words: usize,
    letter_words: usize,
    lexical: usize,
}

/// Las palabras de la página como las arma `normalize`, solo si hay texto para juzgar.
fn lexical_words(g: &SurfaceGeometry, glyphs: usize) -> Words {
    if glyphs < LEXICAL_MIN_WORDS * 3 {
        return Words::default();
    }
    let n = normalize::surface(g);
    let all: Vec<&str> = n.lines.iter().flat_map(|l| &l.words).map(|w| w.text.as_str()).collect();
    let letters: Vec<String> = all
        .iter()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|t| t.chars().count() >= 3 && t.chars().any(char::is_alphabetic))
        .collect();
    Words {
        words: all.len(),
        symbol_words: all.iter().filter(|w| !w.chars().any(char::is_alphanumeric)).count(),
        letter_words: letters.len(),
        lexical: letters.iter().filter(|w| LEXICON.contains(w.as_str())).count(),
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
        } else if self.letter_words >= LEXICAL_MIN_WORDS && (self.lexical as f64) < LEXICAL_RATIO * self.letter_words as f64 || self.mostly_symbols() {
            p.push("garbled_text");
        }
        p.into_iter().map(String::from).collect()
    }

    fn mostly_symbols(&self) -> bool {
        let w = self.words as f64;
        self.words >= SYMBOL_MIN_WORDS && self.symbol_words as f64 >= SYMBOL_RATIO * w && (self.letter_words as f64) < SYMBOL_LETTER_RATIO * w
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
            ("words".into(), self.words as f64),
            ("symbol_words".into(), self.symbol_words as f64),
            ("letter_words".into(), self.letter_words as f64),
            ("lexical".into(), self.lexical as f64),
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

    #[test]
    fn words_outside_the_lexicon_mean_garbled_text() {
        let base = measure(&page(vec![], false), &CollidedFonts::default());
        let with = |letter_words, lexical| Measures { glyphs: 400, text_objects: 40, chars_per_object: 10.0, letter_words, lexical, ..base.clone() };
        assert_eq!(with(60, 3).patterns(), vec!["garbled_text"]);
        assert!(with(60, 12).patterns().is_empty(), "un directorio lleno de nombres propios se lee");
        assert!(with(20, 0).patterns().is_empty(), "muy pocas palabras para juzgar");
    }

    #[test]
    fn a_page_of_symbols_is_garbled_text() {
        let base = measure(&page(vec![], false), &CollidedFonts::default());
        let with = |words, symbol_words, letter_words| Measures { glyphs: 1000, text_objects: 100, chars_per_object: 10.0, words, symbol_words, letter_words, lexical: letter_words, ..base.clone() };
        assert_eq!(with(390, 320, 3).patterns(), vec!["garbled_text"]);
        assert!(with(438, 163, 78).patterns().is_empty(), "una tabla de notas con $ y guiones se lee");
        assert!(with(400, 300, 80).patterns().is_empty(), "símbolos, pero con palabras");
        assert!(with(40, 38, 0).patterns().is_empty(), "muy pocas palabras para juzgar");
    }

    #[test]
    fn the_lexicon_knows_the_usual_words() {
        for w in ["estados", "financieros", "patrimonio", "diciembre"] {
            assert!(LEXICON.contains(w), "{w}");
        }
    }
}

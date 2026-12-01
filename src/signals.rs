use crate::ir::{Geometry, Normal, RenderMode};
use crate::normalize;
use std::collections::BTreeMap;

/// Cheap measurements of a surface, used to route it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signals {
    /// Visible glyphs.
    pub glyphs: usize,
    /// Text objects on the page.
    pub text_objects: usize,
    /// Glyphs per text object.
    pub chars_per_object: f64,
    /// Glyphs containing control characters.
    pub control: usize,
    /// Glyphs with no usable Unicode (replacement, control or private-use characters).
    pub unmapped: usize,
    /// Glyphs painted invisibly, as in an OCR layer.
    pub invisible: usize,
    /// Fraction of the page covered by images.
    pub image_cover: f64,
    /// Strokes and thin rectangles.
    pub strokes: usize,
    /// Normalized words.
    pub words: usize,
    /// Words with no letters or digits.
    pub symbol_words: usize,
    /// Words a lexicon can judge.
    pub letter_words: usize,
}

pub(crate) fn is_control(c: char) -> bool {
    (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r' | '\u{2}')
}

fn is_unmapped(c: char) -> bool {
    c == '\u{FFFD}' || c == '\0' || is_control(c) || ('\u{E000}'..='\u{F8FF}').contains(&c)
}

pub(crate) fn letter_word(w: &str) -> Option<String> {
    let t = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    (t.chars().count() >= 3 && t.chars().any(char::is_alphabetic)).then_some(t)
}

/// Measures a surface, normalizing it first.
pub fn measure(g: &Geometry) -> Signals {
    measure_with(g, &normalize::surface(g))
}

/// Measures a surface that is already normalized.
pub fn measure_with(g: &Geometry, n: &Normal) -> Signals {
    let visible: Vec<_> = g.glyphs.iter().filter(|x| !x.text.trim().is_empty()).collect();
    let glyphs = visible.len();
    let text_objects = g.text_objects as usize;
    let area = (g.width * g.height) as f64;
    let covered = g.images.iter().fold(0.0, |sum, i| sum + i.bbox.area() as f64);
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
    /// Unmapped over visible glyphs.
    pub fn unmapped_ratio(&self) -> f64 {
        ratio(self.unmapped, self.glyphs)
    }

    /// Control over visible glyphs.
    pub fn control_ratio(&self) -> f64 {
        ratio(self.control, self.glyphs)
    }

    /// Symbol words over words.
    pub fn symbol_ratio(&self) -> f64 {
        ratio(self.symbol_words, self.words)
    }

    /// All signals and ratios by name, as policies refer to them.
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
    use crate::ir::{BBox, BLACK, Glyph, ImageBox, Source};

    fn glyph(text: &str, x: f32, mode: RenderMode) -> Glyph {
        let bbox = BBox { x0: x * 6.0, y0: 0.0, x1: x * 6.0 + 5.0, y1: 10.0 };
        Glyph {
            text: text.into(),
            bbox,
            origin: (bbox.x0, 10.0),
            size: 10.0,
            font: "F".into(),
            bold: false,
            italic: false,
            angle: 0.0,
            render_mode: mode,
            color: BLACK,
            source: Source::Native,
            confidence: 1.0,
        }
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
    fn no_images_is_positive_zero_cover() {
        assert!(measure(&page(vec![], 0, false)).image_cover.is_sign_positive());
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
        assert_eq!(letter_word("(Assets:").as_deref(), Some("assets"));
        assert_eq!(letter_word("de"), None, "too short");
        assert_eq!(letter_word("1.234"), None, "no letters");
        assert_eq!(letter_word("i&j").as_deref(), Some("i&j"));
    }
}

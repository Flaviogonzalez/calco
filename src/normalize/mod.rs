//! Normalización: de la geometría de una superficie a palabras y líneas.
//!
//! Solo geometría: no arma bloques, no detecta tablas ni títulos, no usa el idioma y no
//! corrige texto. Lo que descarta es geométrico: el texto invisible que no está sobre una
//! imagen (una capa de OCR huérfana), la negrita falsa (el mismo glifo dibujado dos veces) y
//! los glifos vacíos. Las decisiones de corte viven en [`words`].

pub mod words;

use crate::ir::{Geometry, Line, Normal, Word};

/// La superficie normalizada.
pub fn surface(g: &Geometry) -> Normal {
    let mut lines = Vec::new();
    for (angle, glyphs) in words::readable(g) {
        for l in words::lines(&glyphs) {
            let bbox = l.bbox();
            let words: Vec<Word> = l
                .words
                .into_iter()
                .map(|w| Word { text: w.text, bbox: w.bbox, size: w.size, font: w.font, bold: w.bold, italic: w.italic, color: w.color, source: w.source, confidence: w.confidence })
                .collect();
            if !words.is_empty() {
                lines.push(Line { angle, baseline: l.baseline, bbox, words });
            }
        }
    }
    Normal { width: g.width, height: g.height, lines, strokes: g.strokes.clone(), fills: g.fills.clone(), images: g.images.clone(), links: g.links.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BBox, Glyph, RenderMode, Source, BLACK};

    fn glyph(text: &str, x0: f32, y1: f32) -> Glyph {
        Glyph {
            text: text.into(),
            bbox: BBox { x0, y0: y1 - 10.0, x1: x0 + 5.0, y1 },
            origin: (x0, y1),
            size: 10.0,
            font: "ABCDEF+Arial-BoldMT".into(),
            bold: true,
            italic: false,
            angle: 0.0,
            render_mode: RenderMode::Fill,
            color: BLACK,
            source: Source::Native,
            confidence: 1.0,
        }
    }

    #[test]
    fn a_surface_becomes_lines_of_words_and_drops_orphan_invisible_text() {
        let mut g = Geometry::new(100.0, 100.0);
        g.glyphs = vec![glyph("a", 10.0, 20.0), glyph("b", 15.0, 20.0), glyph("c", 40.0, 20.0), glyph("d", 10.0, 40.0)];
        g.glyphs.push(Glyph { render_mode: RenderMode::Invisible, ..glyph("x", 10.0, 60.0) });
        let n = surface(&g);
        assert_eq!(n.text(), "ab c\nd");
        let w = &n.lines[0].words[0];
        assert_eq!((w.font.as_str(), w.bold, w.source, w.confidence), ("Arial", true, Source::Native, 1.0));
    }

    #[test]
    fn rotated_text_gets_its_own_lines_with_the_angle() {
        let mut g = Geometry::new(100.0, 100.0);
        g.glyphs = vec![glyph("a", 10.0, 20.0), Glyph { angle: 90.0, ..glyph("z", 50.0, 50.0) }];
        let angles: Vec<f32> = surface(&g).lines.iter().map(|l| l.angle).collect();
        assert_eq!(angles, [0.0, 90.0]);
    }

    #[test]
    fn a_rotated_word_goes_back_to_where_it_was_on_the_surface() {
        for angle in [90.0, 180.0, 270.0] {
            let mut g = Geometry::new(100.0, 100.0);
            g.glyphs = vec![Glyph { angle, ..glyph("z", 50.0, 50.0) }];
            let n = surface(&g);
            let l = &n.lines[0];
            let b = l.on_surface(&l.words[0].bbox);
            let want = g.glyphs[0].bbox;
            for (got, want) in [(b.x0, want.x0), (b.y0, want.y0), (b.x1, want.x1), (b.y1, want.y1)] {
                assert!((got - want).abs() < 1e-3, "ángulo {angle}: {b:?}");
            }
        }
    }
}

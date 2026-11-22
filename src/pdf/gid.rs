//! Estrategia: índices de glifo en lugar de caracteres.
//!
//! Una fuente TrueType sin `ToUnicode` cuyo código es el índice del glifo hace que pdfium
//! entregue ese índice como si fuera el carácter. Si la fuente ordena sus glifos según el
//! orden estándar de Mac (el de la tabla `post` formato 1), el índice 3 es el espacio, del 4
//! al 97 sigue ASCII corrido en 29 y del 98 en adelante vienen las letras acentuadas: se puede
//! decodificar sin OCR. Las fuentes de subconjunto que numeran sus glifos en orden de
//! aparición no tienen tabla, y esta estrategia las deja como están (ver
//! `docs/experimentos/glifos-mac.md`).
//!
//! Cuándo correrla es decisión de la política. Lo que decide la estrategia es si su propio
//! resultado sirve: por cada fuente con glifos de control, decodifica y acepta solo si el
//! texto se lee según el léxico que le pasan.

use crate::ir::{Geometry, Source, Step};
use crate::lexicon::Lexicon;
use crate::signals::is_control;
use std::collections::BTreeMap;

/// Índices 98…126 del orden estándar de Mac (los que siguen a `asciitilde`).
const MAC: [char; 29] = ['Ä', 'Å', 'Ç', 'É', 'Ñ', 'Ö', 'Ü', 'á', 'à', 'â', 'ä', 'ã', 'å', 'ç', 'é', 'è', 'ê', 'ë', 'í', 'ì', 'î', 'ï', 'ñ', 'ó', 'ò', 'ô', 'ö', 'õ', 'ú'];

/// Índices altos. Hasta el 158 coinciden con el orden estándar de Mac; desde ahí las fuentes
/// vistas van una posición antes que la lista publicada. Confirmados con texto: 129 ü, 131 °,
/// 135 • (suelto, como viñeta), 158 º, 177 –, 179 “, 180 ”, 203 Í, 207 Ó. Inferidos de la misma
/// lista corrida: 178 —, 181 ‘, 182 ’, 200 Á, 211 Ú.
const HIGH: [(u32, char); 14] = [
    (129, 'ü'),
    (131, '°'),
    (135, '•'),
    (158, 'º'),
    (177, '–'),
    (178, '—'),
    (179, '“'),
    (180, '”'),
    (181, '‘'),
    (182, '’'),
    (200, 'Á'),
    (203, 'Í'),
    (207, 'Ó'),
    (211, 'Ú'),
];

/// Criterio de aceptación: una fuente se decodifica si tiene al menos estos glifos de control,
/// y el texto decodificado da al menos `MIN_WORDS` palabras de letras con la mitad en el léxico.
const MIN_CONTROL: usize = 3;
const MIN_WORDS: usize = 5;
const MIN_KNOWN: f64 = 0.5;

pub const NAME: &str = concat!("gid-mac@", env!("CARGO_PKG_VERSION"));

fn mac(c: char) -> char {
    match c as u32 {
        3..=97 => char::from_u32(c as u32 + 29).unwrap(),
        g @ 98..=126 => MAC[(g - 98) as usize],
        g => HIGH.iter().find(|(i, _)| *i == g).map_or(c, |(_, ch)| *ch),
    }
}

/// Lo que hizo [`repair_mac`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Repair {
    /// Las fuentes decodificadas.
    pub fonts: Vec<String>,
    /// Las fuentes con glifos de control que no pasaron el criterio (otro orden de glifos).
    pub rejected: Vec<String>,
    /// Glifos cambiados.
    pub glyphs: usize,
}

impl Repair {
    pub fn step(&self) -> Step {
        let measures = BTreeMap::from([("fonts".into(), self.fonts.len() as f64), ("rejected".into(), self.rejected.len() as f64), ("glyphs".into(), self.glyphs as f64)]);
        Step::new(NAME).accepted(self.glyphs > 0).measures(measures).note(if self.fonts.is_empty() { String::new() } else { self.fonts.join(", ") })
    }
}

/// Decodifica en orden Mac las fuentes de la página cuyo texto, decodificado, se lee según
/// `lexicon`. Los glifos cambiados quedan como [`Source::Repaired`].
pub fn repair_mac(g: &mut Geometry, lexicon: &Lexicon) -> Repair {
    let mut fonts: BTreeMap<&str, (usize, String)> = BTreeMap::new();
    for x in &g.glyphs {
        let e = fonts.entry(x.font.as_str()).or_default();
        e.0 += x.text.chars().filter(|&c| is_control(c)).count();
        e.1.extend(x.text.chars().map(mac));
    }
    let mut out = Repair::default();
    for (font, (control, text)) in fonts {
        if control < MIN_CONTROL {
            continue;
        }
        let c = lexicon.coverage_of_text(&text);
        if c.letter_words >= MIN_WORDS && c.ratio() >= MIN_KNOWN {
            out.fonts.push(font.to_string());
        } else {
            out.rejected.push(font.to_string());
        }
    }
    for x in g.glyphs.iter_mut().filter(|x| out.fonts.contains(&x.font)) {
        x.text = x.text.chars().map(mac).collect();
        x.source = Source::Repaired;
        out.glyphs += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BBox, Glyph, RenderMode, BLACK};

    fn lexicon() -> Lexicon {
        Lexicon::from_lines("los\nmontos\nlas\nescalas\najustan\nanualmente\npara\nejercicios\nantigüedad\nbanco\najuste\nde\níndice")
    }

    fn page(font: &str, text: &str) -> Geometry {
        let mut g = Geometry::new(600.0, 800.0);
        for (i, c) in text.chars().enumerate() {
            let x = i as f32 * 5.0;
            g.glyphs.push(Glyph { text: c.into(), bbox: BBox { x0: x, y0: 0.0, x1: x + 5.0, y1: 10.0 }, origin: (x, 10.0), size: 10.0, font: font.into(), bold: false, italic: false, angle: 0.0, render_mode: RenderMode::Fill, color: BLACK, source: Source::Native, confidence: 1.0 });
        }
        g
    }

    fn text(g: &Geometry) -> String {
        g.glyphs.iter().map(|x| x.text.as_str()).collect()
    }

    #[test]
    fn mac_ordered_glyph_indices_decode() {
        // "los montos de las escalas se ajustan anualmente en el año 2021"
        let mut g = page("ABCDEF+Arial", "ORV\u{3}PRQWRV\u{3}GH\u{3}ODV\u{3}HVFDODV\u{3}VH\u{3}DMXVWDQ\u{3}DQXDOPHQWH\u{3}HQ\u{3}HO\u{3}DxR\u{3}\u{15}\u{13}\u{15}\u{14}");
        let r = repair_mac(&mut g, &lexicon());
        assert!(r.glyphs > 0);
        assert_eq!(text(&g), "los montos de las escalas se ajustan anualmente en el año 2021");
        assert!(g.glyphs.iter().all(|x| x.source == Source::Repaired));
        assert!(r.step().accepted);
    }

    #[test]
    fn high_indices_decode_accented_capitals_and_dashes() {
        // "Índice de la antigüedad –de ajuste “Banco” para los ejercicios"
        let mut g = page("ABCDEF+Arial", "\u{cb}QGLFH\u{3}GH\u{3}OD\u{3}DQWLJ\u{81}HGDG\u{3}\u{b1}GH\u{3}DMXVWH\u{3}\u{b3}%DQFR\u{b4}\u{3}SDUD\u{3}ORV\u{3}HMHUFLFLRV");
        assert!(repair_mac(&mut g, &lexicon()).glyphs > 0);
        assert_eq!(text(&g), "Índice de la antigüedad –de ajuste “Banco” para los ejercicios");
    }

    #[test]
    fn glyphs_numbered_in_order_of_use_stay() {
        let raw = "\u{3}\u{4}\u{5}\u{6}\u{7}\u{8} \u{4}\u{9}\u{a}\u{5} \u{b}\u{c}\u{3}\u{d} \u{e}\u{f}\u{10}\u{11}";
        let mut g = page("XYZ+Font", raw);
        let r = repair_mac(&mut g, &lexicon());
        assert_eq!((r.glyphs, r.rejected.len()), (0, 1));
        assert_eq!(text(&g), raw);
    }

    #[test]
    fn a_healthy_font_is_left_alone() {
        let mut g = page("Arial", "los montos de las escalas se ajustan");
        assert_eq!(repair_mac(&mut g, &lexicon()), Repair::default());
    }

    #[test]
    fn without_a_lexicon_nothing_is_accepted() {
        let mut g = page("ABCDEF+Arial", "ORV\u{3}PRQWRV\u{3}GH\u{3}ODV\u{3}HVFDODV\u{3}VH\u{3}DMXVWDQ");
        assert_eq!(repair_mac(&mut g, &Lexicon::default()).glyphs, 0);
    }
}

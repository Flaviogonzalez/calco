//! Fuentes TrueType sin `ToUnicode` cuyo código es el índice del glifo. pdfium entrega ese
//! índice como si fuera el carácter, y si los glifos siguen el orden estándar de Mac (el de la
//! tabla `post` formato 1) el texto queda corrido en 29: el espacio sale como U+0003, los
//! dígitos como U+0013…U+001C, la "p" como "S" ("SDUD" por "para"). Un carácter de control en
//! el texto de un glifo nunca es legítimo, así que es la señal; la decodificación se acepta
//! solo si el resultado cae en el léxico, porque otras fuentes numeran sus glifos en orden de
//! aparición y para esas no hay tabla (quedan para `unmapped_font`).
//! Ver `docs/experimentos/glifos-mac.md`.

use crate::measure::LEXICON;
use ir::SurfaceGeometry;
use std::collections::BTreeMap;

/// Índices 98…126 del orden estándar de Mac, los que siguen a `asciitilde`.
const MAC: [char; 29] = ['Ä', 'Å', 'Ç', 'É', 'Ñ', 'Ö', 'Ü', 'á', 'à', 'â', 'ä', 'ã', 'å', 'ç', 'é', 'è', 'ê', 'ë', 'í', 'ì', 'î', 'ï', 'ñ', 'ó', 'ò', 'ô', 'ö', 'õ', 'ú'];
/// Índices altos vistos en el corpus (`lab/examples/glifos_altos.rs`). Hasta el 158 coinciden con
/// el orden estándar de Mac; desde ahí las fuentes del corpus van una posición antes que la lista
/// publicada. Confirmados con texto: 129 ü, 131 °, 135 • (suelto, como viñeta), 158 º, 177 –, 179 “, 180 ”, 203 Í, 207 Ó.
/// Inferidos de la misma lista corrida: 178 —, 181 ‘, 182 ’, 200 Á, 211 Ú.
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
/// Glifos de control que hacen sospechar de una fuente.
const MIN_CONTROL: usize = 3;
/// Palabras con letras que tiene que dar la fuente decodificada para juzgarla.
const MIN_WORDS: usize = 5;
/// Proporción de esas palabras que tiene que estar en el léxico.
const MIN_LEXICAL: f64 = 0.5;

/// U+0002 no cuenta: es la marca con la que pdfium señala el guion de fin de línea.
pub fn is_control(c: char) -> bool {
    (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r' | '\u{2}')
}

/// El carácter que dibuja el glifo de índice `c` en el orden estándar de Mac. Los índices
/// fuera de la tabla quedan como están.
fn mac(c: char) -> char {
    match c as u32 {
        3..=97 => char::from_u32(c as u32 + 29).unwrap(),
        g @ 98..=126 => MAC[(g - 98) as usize],
        g => HIGH.iter().find(|(i, _)| *i == g).map_or(c, |(_, ch)| *ch),
    }
}

/// Decodifica en el lugar las fuentes de la página que pasan la prueba; devuelve cuántos
/// glifos cambió.
pub fn repair(g: &mut SurfaceGeometry) -> usize {
    let mut fonts: BTreeMap<&str, (usize, String)> = BTreeMap::new();
    for x in &g.glyphs {
        let e = fonts.entry(x.font.as_str()).or_default();
        e.0 += x.text.chars().filter(|&c| is_control(c)).count();
        e.1.extend(x.text.chars().map(mac));
    }
    let good: Vec<String> = fonts.into_iter().filter(|(_, (n, text))| *n >= MIN_CONTROL && reads(text)).map(|(f, _)| f.to_string()).collect();
    let mut changed = 0;
    for x in g.glyphs.iter_mut().filter(|x| good.contains(&x.font)) {
        x.text = x.text.chars().map(mac).collect();
        changed += 1;
    }
    changed
}

/// ¿El texto decodificado se lee? Las palabras de una fuente salen en orden de dibujo, que
/// alcanza para juzgar: los espacios vuelven con la decodificación.
fn reads(text: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| w.chars().count() >= 3 && w.chars().all(char::is_alphabetic))
        .collect();
    words.len() >= MIN_WORDS && words.iter().filter(|w| LEXICON.contains(w.as_str())).count() as f64 >= MIN_LEXICAL * words.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{BBox, Glyph, RenderMode};

    fn page(font: &str, text: &str) -> SurfaceGeometry {
        let mut g = SurfaceGeometry::new(600.0, 800.0);
        for (i, c) in text.chars().enumerate() {
            let x = i as f32 * 5.0;
            g.glyphs.push(Glyph { text: c.into(), bbox: BBox { x0: x, y0: 0.0, x1: x + 5.0, y1: 10.0 }, origin: (x, 10.0), size: 10.0, font: font.into(), weight: None, italic: false, angle: 0.0, render_mode: RenderMode::Fill, color: None, object: Some(0), confidence: None });
        }
        g
    }

    fn text(g: &SurfaceGeometry) -> String {
        g.glyphs.iter().map(|x| x.text.as_str()).collect()
    }

    #[test]
    fn mac_ordered_glyph_indices_decode() {
        // "los montos de las escalas se ajustan anualmente en el año 2021"
        let mut g = page("ABCDEF+Arial", "ORV\u{3}PRQWRV\u{3}GH\u{3}ODV\u{3}HVFDODV\u{3}VH\u{3}DMXVWDQ\u{3}DQXDOPHQWH\u{3}HQ\u{3}HO\u{3}DxR\u{3}\u{15}\u{13}\u{15}\u{14}");
        assert!(repair(&mut g) > 0);
        assert_eq!(text(&g), "los montos de las escalas se ajustan anualmente en el año 2021");
    }

    #[test]
    fn high_indices_decode_accented_capitals_and_dashes() {
        // "Índice de la antigüedad –de ajuste “Banco” para los ejercicios"
        let mut g = page("ABCDEF+Arial", "\u{cb}QGLFH\u{3}GH\u{3}OD\u{3}DQWLJ\u{81}HGDG\u{3}\u{b1}GH\u{3}DMXVWH\u{3}\u{b3}%DQFR\u{b4}\u{3}SDUD\u{3}ORV\u{3}HMHUFLFLRV");
        assert!(repair(&mut g) > 0);
        assert_eq!(text(&g), "Índice de la antigüedad –de ajuste “Banco” para los ejercicios");
    }

    #[test]
    fn glyphs_numbered_in_order_of_use_stay() {
        let raw = "\u{3}\u{4}\u{5}\u{6}\u{7}\u{8} \u{4}\u{9}\u{a}\u{5} \u{b}\u{c}\u{3}\u{d} \u{e}\u{f}\u{10}\u{11}";
        let mut g = page("XYZ+Font", raw);
        assert_eq!(repair(&mut g), 0);
        assert_eq!(text(&g), raw);
    }

    #[test]
    fn a_healthy_font_is_left_alone() {
        let mut g = page("Arial", "los montos de las escalas se ajustan");
        assert_eq!(repair(&mut g), 0);
    }
}

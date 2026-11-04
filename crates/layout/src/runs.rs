//! Palabras → texto con tramos: el formato de cada palabra sale de sus glifos (familia,
//! tamaño, color, peso, inclinación) y de lo que la hoja dibuja alrededor de ella. Una raya
//! fina debajo es subrayado, una que la cruza es tachado, un rectángulo de color detrás es
//! resaltado y una anotación de vínculo encima, el vínculo. Un tramo más chico y más alto que
//! el resto de su línea es un superíndice.

use crate::words::{Line, Word};
use ir::{BBox, CharFormat, Fill, LinkBox, Run, Script, Stroke, hex, merge_runs};

/// Un tramo que mide menos que esto respecto de su línea puede ser un índice.
const SCRIPT_SIZE: f32 = 0.85;

/// Lo que la hoja dibuja además del texto.
#[derive(Clone, Copy, Default)]
pub struct Ink<'a> {
    pub strokes: &'a [Stroke],
    pub fills: &'a [Fill],
    pub links: &'a [LinkBox],
}

/// El texto de un bloque, con sus tramos.
#[derive(Debug, Clone, PartialEq)]
pub struct Styled {
    pub text: String,
    pub runs: Vec<Run>,
    pub confidence: Option<f32>,
}

fn centre(b: &BBox) -> (f32, f32) {
    ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0)
}

fn inside(p: (f32, f32), b: &BBox) -> bool {
    b.x0 <= p.0 && p.0 <= b.x1 && b.y0 <= p.1 && p.1 <= b.y1
}

/// Medio punto: lo que distingue Word, y lo que absorbe el ruido de los tamaños escalados.
pub fn half(v: f32) -> f32 {
    (v * 2.0).round() / 2.0
}

/// Una raya que empieza o termina más lejos que esto (× tamaño) del borde de una palabra no
/// marca texto: es un borde (de celda, de tabla) que pasa por ahí.
const HUG: f32 = 1.0;

/// Distancia de un trazo vertical al extremo de una raya para cerrarla, en puntos.
const JOINT: f32 = 3.5;

/// La raya termina contra un trazo vertical: es el lado de una celda o de un recuadro.
fn closed(stroke: &BBox, strokes: &[Stroke]) -> bool {
    let y = (stroke.y0 + stroke.y1) / 2.0;
    let meets = |x: f32| strokes.iter().any(|v| !v.horizontal && (v.bbox.x0 + v.bbox.x1) / 2.0 - x <= JOINT && x - (v.bbox.x0 + v.bbox.x1) / 2.0 <= JOINT && v.bbox.y0 - JOINT <= y && y <= v.bbox.y1 + JOINT);
    meets(stroke.x0) || meets(stroke.x1)
}

/// La raya pasa por la palabra y se ajusta al texto del renglón: empieza donde empieza una
/// palabra y termina donde termina otra (la misma, si marca una sola).
fn covers(stroke: &BBox, w: &Word, line: &[Word]) -> bool {
    let overlap = stroke.x1.min(w.bbox.x1) - stroke.x0.max(w.bbox.x0);
    let tol = HUG * w.size;
    overlap >= 0.8 * w.bbox.width() && line.iter().any(|a| (stroke.x0 - a.bbox.x0).abs() <= tol) && line.iter().any(|b| (stroke.x1 - b.bbox.x1).abs() <= tol)
}

/// Una raya fina horizontal pegada al pie de la palabra, ajustada al texto de su renglón y
/// que no es el lado de una celda.
pub fn underlined(w: &Word, line: &[Word], strokes: &[Stroke]) -> bool {
    strokes.iter().any(|s| s.horizontal && covers(&s.bbox, w, line) && (s.bbox.y0 - w.bbox.y1).abs() <= 0.3 * w.size && !closed(&s.bbox, strokes))
}

fn struck(w: &Word, line: &[Word], strokes: &[Stroke]) -> bool {
    let h = w.bbox.height();
    strokes.iter().any(|s| {
        let y = (s.bbox.y0 + s.bbox.y1) / 2.0;
        s.horizontal && covers(&s.bbox, w, line) && y > w.bbox.y0 + 0.35 * h && y < w.bbox.y0 + 0.7 * h
    })
}

fn highlight(w: &Word, fills: &[Fill]) -> Option<String> {
    let c = centre(&w.bbox);
    fills.iter().find_map(|f| {
        let [r, g, b, a] = f.color?;
        let white = r > 240 && g > 240 && b > 240;
        (!white && a > 0 && inside(c, &f.bbox) && f.bbox.height() <= 3.0 * w.size).then(|| hex([r, g, b]))
    })
}

/// El formato de la palabra `w` del renglón `line`, sin el índice (que es de cada tramo de
/// glifos).
pub(crate) fn word_format(w: &Word, line: &[Word], ink: &Ink) -> CharFormat {
    CharFormat {
        font: w.font.clone(),
        size: half(w.size),
        color: hex(w.color),
        bold: w.bold,
        italic: w.italic,
        underline: underlined(w, line, ink.strokes),
        strike: struck(w, line, ink.strokes),
        highlight: highlight(w, ink.fills),
        ..Default::default()
    }
}

/// El formato del espacio entre dos palabras: el de las dos si coinciden; si no, lo que las
/// dos comparten (un espacio entre una palabra en negrita y otra normal no es negrita).
fn between(a: &Run, b: &Run) -> Run {
    if a.same_as(b) {
        return Run { len: 1, ..a.clone() };
    }
    let base = if a.format.script == Script::Normal { a } else { b };
    let f = &base.format;
    let format = CharFormat {
        bold: a.format.bold && b.format.bold,
        italic: a.format.italic && b.format.italic,
        underline: a.format.underline && b.format.underline,
        strike: a.format.strike && b.format.strike,
        script: Script::Normal,
        highlight: a.format.highlight.clone().filter(|h| b.format.highlight.as_ref() == Some(h)),
        ..f.clone()
    };
    Run {
        len: 1,
        format,
        style: None,
        link: a.link.clone().filter(|l| b.link.as_ref() == Some(l)),
        note: None,
        confidence: a.confidence.filter(|c| b.confidence == Some(*c)),
    }
}

/// El texto de las líneas, con una palabra tras otra separadas por un espacio, y sus tramos.
pub fn styled(lines: &[Line], ink: &Ink) -> Styled {
    let mut text = String::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut prev: Option<Run> = None;
    for line in lines {
        // El tamaño y el pie de la línea, por lo que más caracteres ocupa.
        let size = crate::blocks::dominant_size(line.words.iter()).unwrap_or(10.0);
        let mut feet: Vec<f32> = line.words.iter().flat_map(|w| w.segs.iter()).filter(|s| s.1 >= SCRIPT_SIZE * size).map(|s| s.2).collect();
        feet.sort_by(f32::total_cmp);
        let foot = feet.get(feet.len() / 2).copied().unwrap_or(line.baseline);
        for w in &line.words {
            let format = word_format(w, &line.words, ink);
            let link = ink.links.iter().find(|l| inside(centre(&w.bbox), &l.bbox)).map(|l| l.uri.clone());
            let mut word_runs: Vec<Run> = Vec::new();
            let segs: Vec<(usize, f32, f32)> = if w.segs.is_empty() { vec![(w.text.chars().count(), w.size, w.bbox.y1)] } else { w.segs.clone() };
            let chars: Vec<char> = w.text.chars().collect();
            let mut at = 0;
            for (k, (n, seg_size, seg_foot)) in segs.into_iter().enumerate() {
                let seg: String = chars[at.min(chars.len())..(at + n).min(chars.len())].iter().collect();
                at += n;
                // Un índice va pegado a lo anterior ("pesos¹") o es una llamada corta sin letras
                // ("1", "(1)", "*"). Las cajas de OCR son demasiado irregulares para decidirlo.
                let call = k == 0 && seg.chars().count() <= 3 && !seg.chars().any(char::is_alphabetic);
                let candidate = w.confidence.is_none() && ((k > 0 && !seg.starts_with(' ')) || call) && seg_size < SCRIPT_SIZE * size && size - seg_size >= 1.5;
                let script = if candidate && seg_foot < foot - 0.2 * size {
                    Script::Super
                } else if candidate && seg_foot > foot + 0.1 * size {
                    Script::Sub
                } else {
                    Script::Normal
                };
                let size = if script == Script::Normal { format.size } else { half(seg_size) };
                word_runs.push(Run { link: link.clone(), confidence: w.confidence, ..Run::new(n, CharFormat { script, size, ..format.clone() }) });
            }
            if let (Some(p), Some(first)) = (&prev, word_runs.first()) {
                text.push(' ');
                runs.push(between(p, first));
            }
            text.push_str(&w.text);
            prev = word_runs.last().cloned();
            runs.extend(word_runs);
        }
    }
    let confidence = lines.iter().flat_map(|l| l.words.iter()).filter_map(|w| w.confidence).reduce(f32::min);
    // Los segmentos cuentan caracteres de glifos: si alguno no coincide con el texto (un
    // glifo de varios caracteres), el texto manda.
    let n = text.chars().count();
    let sum: usize = runs.iter().map(|r| r.len as usize).sum();
    if sum != n
        && let Some(last) = runs.last_mut()
    {
        last.len = (last.len as i64 + n as i64 - sum as i64).max(0) as u32;
    }
    Styled { text, runs: merge_runs(runs), confidence }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x0: f32, size: f32, bold: bool) -> Word {
        let w = 0.5 * size * text.chars().count() as f32;
        let bbox = BBox { x0, y0: 100.0 - size, x1: x0 + w, y1: 100.0 };
        Word { text: text.into(), bbox, size, bold, italic: false, confidence: None, font: "Arial".into(), color: [0, 0, 0], segs: vec![(text.chars().count(), size, 100.0)] }
    }

    fn line(words: Vec<Word>) -> Line {
        Line { baseline: 100.0, words }
    }

    #[test]
    fn bold_word_is_its_own_run_and_the_space_before_is_not_bold() {
        let s = styled(&[line(vec![word("en", 10.0, 10.0, false), word("pesos", 30.0, 10.0, true)])], &Ink::default());
        assert_eq!(s.text, "en pesos");
        assert_eq!(s.runs.iter().map(|r| (r.len, r.format.bold)).collect::<Vec<_>>(), [(3, false), (5, true)]);
    }

    #[test]
    fn small_raised_glyphs_are_a_superscript() {
        let mut w = word("pesos1", 10.0, 10.0, false);
        w.segs = vec![(5, 10.0, 100.0), (1, 6.0, 96.0)];
        let s = styled(&[line(vec![w])], &Ink::default());
        assert_eq!(s.runs.len(), 2);
        assert_eq!((s.runs[1].format.script, s.runs[1].format.size), (Script::Super, 6.0));
    }

    #[test]
    fn a_thin_rule_under_the_word_is_underline_and_a_link_box_over_it_a_link() {
        let w = word("CNV", 10.0, 10.0, false);
        let strokes = [Stroke { bbox: BBox { x0: 10.0, y0: 101.0, x1: 25.0, y1: 101.5 }, horizontal: true, filled: true, color: None }];
        let links = [LinkBox { bbox: BBox { x0: 5.0, y0: 85.0, x1: 30.0, y1: 105.0 }, uri: "https://www.cnv.gov.ar".into() }];
        let s = styled(&[line(vec![w])], &Ink { strokes: &strokes, fills: &[], links: &links });
        assert!(s.runs[0].format.underline);
        assert_eq!(s.runs[0].link.as_deref(), Some("https://www.cnv.gov.ar"));
    }

    #[test]
    fn a_cell_border_that_starts_before_the_text_is_not_underline() {
        // "Términos" en una cabecera; el borde inferior de su celda empieza 40 pt antes.
        let w = word("Términos", 50.0, 10.0, true);
        let border = [Stroke { bbox: BBox { x0: 10.0, y0: 101.0, x1: 140.0, y1: 101.5 }, horizontal: true, filled: true, color: None }];
        assert!(!styled(&[line(vec![w.clone()])], &Ink { strokes: &border, fills: &[], links: &[] }).runs[0].format.underline);
        // Una raya que va del comienzo de una palabra al final de la siguiente sí lo es.
        let next = word("técnicos", 95.0, 10.0, true);
        let under = [Stroke { bbox: BBox { x0: 50.0, y0: 101.0, x1: next.bbox.x1, y1: 101.5 }, horizontal: true, filled: true, color: None }];
        let s = styled(&[line(vec![w.clone(), next.clone()])], &Ink { strokes: &under, fills: &[], links: &[] });
        assert!(s.runs.iter().all(|r| r.format.underline));
        // La misma raya cerrada por los lados verticales de una celda es su borde.
        let side = |x: f32| Stroke { bbox: BBox { x0: x - 0.25, y0: 80.0, x1: x + 0.25, y1: 101.5 }, horizontal: false, filled: true, color: None };
        let cell = [under[0].clone(), side(50.0), side(next.bbox.x1)];
        assert!(!styled(&[line(vec![w, next])], &Ink { strokes: &cell, fills: &[], links: &[] }).runs[0].format.underline);
    }

    #[test]
    fn a_coloured_box_behind_the_word_is_a_highlight() {
        let fills = [Fill { bbox: BBox { x0: 8.0, y0: 88.0, x1: 40.0, y1: 102.0 }, color: Some([255, 255, 0, 255]) }];
        let s = styled(&[line(vec![word("Total", 10.0, 10.0, false)])], &Ink { strokes: &[], fills: &fills, links: &[] });
        assert_eq!(s.runs[0].format.highlight.as_deref(), Some("#FFFF00"));
    }
}

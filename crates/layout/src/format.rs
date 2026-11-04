//! El formato de párrafo de un bloque, deducido de sus líneas contra la caja de texto de la
//! hoja: dónde empiezan y terminan las líneas dice la alineación y las sangrías, y la
//! distancia entre sus pies, el interlineado. El espacio antes y después lo pone la fase de
//! la hoja, que conoce a los vecinos.

use crate::words::Line;
use ir::{Align, BBox, Indent, ParagraphFormat};

/// Dos bordes a menos de esto (en puntos) están alineados.
const ALIGNED: f32 = 2.5;

fn spread(v: &[f32]) -> f32 {
    let lo = v.iter().copied().fold(f32::MAX, f32::min);
    let hi = v.iter().copied().fold(f32::MIN, f32::max);
    if v.is_empty() { 0.0 } else { hi - lo }
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

fn r1(v: f32) -> f32 {
    (v * 2.0).round() / 2.0
}

/// `content` es la caja que ocupa el texto horizontal de la hoja; `line_height` el
/// interlineado típico de la hoja, para un bloque de una línea.
pub fn paragraph(lines: &[Line], content: BBox, line_height: f32) -> ParagraphFormat {
    let boxes: Vec<BBox> = lines.iter().map(Line::bbox).collect();
    let lefts: Vec<f32> = boxes.iter().map(|b| b.x0).collect();
    let rights: Vec<f32> = boxes.iter().map(|b| b.x1).collect();
    let width = content.width().max(1.0);
    let n = boxes.len();

    let align = if n >= 2 {
        let body_lefts = &lefts[1..];
        let lefts_aligned = spread(body_lefts) <= ALIGNED;
        let rights_but_last = spread(&rights[..n - 1]) <= ALIGNED;
        let centres: Vec<f32> = boxes.iter().map(|b| (b.x0 + b.x1) / 2.0).collect();
        if lefts_aligned && rights_but_last && n >= 3 {
            Align::Justify
        } else if lefts_aligned || spread(&lefts) <= ALIGNED {
            Align::Left
        } else if spread(&rights) <= ALIGNED {
            Align::Right
        } else if spread(&centres) <= ALIGNED {
            Align::Center
        } else {
            Align::Left
        }
    } else {
        let b = boxes.first().copied().unwrap_or(content);
        let centre = (b.x0 + b.x1) / 2.0;
        let content_centre = (content.x0 + content.x1) / 2.0;
        if (centre - content_centre).abs() <= 0.02 * width && b.x0 - content.x0 > 0.1 * width {
            Align::Center
        } else if (content.x1 - b.x1) <= ALIGNED && b.x0 - content.x0 > 0.2 * width {
            Align::Right
        } else {
            Align::Left
        }
    };

    let indent = match align {
        // La posición de un texto centrado o a la derecha la explica la alineación.
        Align::Center | Align::Right => Indent::default(),
        _ => {
            let body_left = if n >= 2 { median(lefts[1..].to_vec()).unwrap_or(lefts[0]) } else { lefts.first().copied().unwrap_or(content.x0) };
            let first = lefts.first().map_or(0.0, |&f| f - body_left);
            let right = if align == Align::Justify { (content.x1 - rights.iter().copied().fold(f32::MIN, f32::max)).max(0.0) } else { 0.0 };
            Indent { left: r1((body_left - content.x0).max(0.0)), right: r1(right), first_line: if first.abs() < 1.0 { 0.0 } else { r1(first) } }
        }
    };

    let line_height = if n >= 2 {
        let sizes: Vec<f32> = lines.iter().map(Line::size).collect();
        let size = median(sizes).unwrap_or(10.0).max(1.0);
        let gaps: Vec<f32> = lines.windows(2).map(|p| p[1].baseline - p[0].baseline).filter(|g| *g > 0.0).collect();
        median(gaps).map_or(line_height, |g| g / size)
    } else {
        line_height
    };
    ParagraphFormat { align, indent, space_before: 0.0, space_after: 0.0, line_height: (line_height * 100.0).round() / 100.0 }
}

/// El interlineado típico de la hoja: la mediana entre líneas seguidas de un mismo bloque,
/// como múltiplo del tamaño.
pub fn typical_line_height(blocks: &[Vec<Line>]) -> f32 {
    let ratios: Vec<f32> = blocks
        .iter()
        .flat_map(|ls| ls.windows(2).map(|p| (p[1].baseline - p[0].baseline) / p[0].size().max(1.0)))
        .filter(|r| (0.8..=3.0).contains(r))
        .collect();
    median(ratios).unwrap_or(1.15)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::Word;

    fn line(x0: f32, x1: f32, baseline: f32) -> Line {
        let bbox = BBox { x0, y0: baseline - 10.0, x1, y1: baseline };
        Line { baseline, words: vec![Word { text: "x".into(), bbox, size: 10.0, bold: false, italic: false, confidence: None, font: "Arial".into(), color: [0; 3], segs: vec![] }] }
    }

    const PAGE: BBox = BBox { x0: 50.0, y0: 50.0, x1: 550.0, y1: 800.0 };

    #[test]
    fn justified_paragraph_with_first_line_indent() {
        let ls = [line(70.0, 550.0, 100.0), line(50.0, 550.0, 112.0), line(50.0, 549.0, 124.0), line(50.0, 300.0, 136.0)];
        let f = paragraph(&ls, PAGE, 1.15);
        assert_eq!(f.align, Align::Justify);
        assert_eq!((f.indent.left, f.indent.first_line), (0.0, 20.0));
        assert_eq!(f.line_height, 1.2);
    }

    #[test]
    fn hanging_indent_is_negative() {
        let ls = [line(50.0, 400.0, 100.0), line(70.0, 300.0, 112.0)];
        let f = paragraph(&ls, PAGE, 1.15);
        assert_eq!((f.align, f.indent.left, f.indent.first_line), (Align::Left, 20.0, -20.0));
    }

    #[test]
    fn single_lines_centred_or_to_the_right() {
        assert_eq!(paragraph(&[line(250.0, 350.0, 100.0)], PAGE, 1.15).align, Align::Center);
        assert_eq!(paragraph(&[line(400.0, 550.0, 100.0)], PAGE, 1.15).align, Align::Right);
        assert_eq!(paragraph(&[line(50.0, 200.0, 100.0)], PAGE, 1.15).align, Align::Left);
    }
}

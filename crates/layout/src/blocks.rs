//! Líneas que no son tabla → bloques de texto (párrafos y encabezados).

use crate::words::{Line, Word};

/// Un hueco de más de 2,5 × tamaño dentro de una línea la parte en tramos: dos columnas de
/// texto, o firmas lado a lado, no son una sola línea.
const SEGMENT_GAP: f32 = 2.5;

fn segments(line: &Line) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for w in &line.words {
        match out.last_mut() {
            Some(s) if w.bbox.x0 - s.words.last().unwrap().bbox.x1 <= SEGMENT_GAP * w.size => s.words.push(w.clone()),
            _ => out.push(Line { baseline: line.baseline, words: vec![w.clone()] }),
        }
    }
    out
}

fn all_bold(l: &Line) -> bool {
    l.words.iter().all(|w| w.bold)
}

/// Agrupa tramos en bloques: un tramo sigue al último de un bloque si está en la línea de
/// abajo (a menos de 1,6 × tamaño), se superpone en x, tiene casi el mismo tamaño y el
/// mismo peso. Los bloques salen en el orden en que empiezan, de arriba hacia abajo.
pub fn group(lines: &[Line]) -> Vec<Vec<Line>> {
    let mut blocks: Vec<Vec<Line>> = Vec::new();
    for seg in lines.iter().flat_map(segments) {
        let b = seg.bbox();
        let fits = |block: &Vec<Line>| {
            let last = block.last().unwrap();
            let lb = last.bbox();
            let dy = seg.baseline - last.baseline;
            let (s0, s1) = (seg.size(), last.size());
            dy > 0.0 && dy <= 1.6 * s0.max(s1) && b.x0 < lb.x1 && b.x1 > lb.x0 && s0.max(s1) <= 1.2 * s0.min(s1) && all_bold(&seg) == all_bold(last)
        };
        match blocks.iter_mut().rev().find(|bl| fits(bl)) {
            Some(bl) => bl.push(seg),
            None => blocks.push(vec![seg]),
        }
    }
    blocks
}

/// El tamaño que más texto ocupa, redondeado a medio punto.
pub fn dominant_size<'a>(words: impl Iterator<Item = &'a Word>) -> Option<f32> {
    let mut by_size: Vec<(i32, usize)> = Vec::new();
    for w in words {
        let k = (w.size * 2.0).round() as i32;
        let n = w.text.chars().count();
        match by_size.iter_mut().find(|(s, _)| *s == k) {
            Some((_, c)) => *c += n,
            None => by_size.push((k, n)),
        }
    }
    // Empate: el más chico, para que no dependa del orden.
    by_size.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(k, _)| k as f32 / 2.0)
}

/// Encabezado: hasta 3 líneas y 200 caracteres, y más grande que el cuerpo o entero en
/// negrita sin terminar en punto. Por tamaño, peso y posición; nunca por lo que dice.
pub fn is_heading(lines: &[Line], text: &str, size: f32, body: f32) -> bool {
    // Sin letras (importes, guiones) no es un título, en ningún alfabeto.
    let short = lines.len() <= 3 && text.chars().count() <= 200 && text.chars().any(char::is_alphabetic);
    let bigger = size >= 1.15 * body;
    let bold = lines.iter().all(all_bold) && !text.ends_with('.') && size >= 0.95 * body;
    short && (bigger || bold)
}

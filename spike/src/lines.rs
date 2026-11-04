// Layout de página, primer escalón: glifos → palabras → líneas, solo con geometría.

use crate::ir::{BBox, PageIr};
use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
pub struct Word {
    pub text: String,
    pub bbox: BBox,
    pub size: f32,
    pub bold: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct Line {
    pub baseline: f32,
    pub words: Vec<Word>,
}

impl Line {
    pub fn x0(&self) -> f32 {
        self.words[0].bbox.x0
    }
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }
}

/// Fracción del tamaño de fuente a partir de la cual un hueco entre glifos separa palabras.
/// Umbral fijo del spike; el diseño prevé reemplazarlo por el corte bimodal por línea.
const WORD_GAP: f32 = 0.2;

pub fn build(ir: &PageIr) -> Vec<Line> {
    // Glifos reales, con su baseline. Los espacios del PDF cuentan como separador.
    let mut gs: Vec<_> = ir.glyphs.iter().filter(|g| !g.generated && g.ch != "\r" && g.ch != "\n").collect();
    gs.sort_by(|a, b| a.origin.1.total_cmp(&b.origin.1).then(a.origin.0.total_cmp(&b.origin.0)));

    // Líneas: baselines dentro de 0.3 × tamaño de fuente.
    let mut rows: Vec<Vec<&crate::ir::Glyph>> = Vec::new();
    for g in gs {
        match rows.last_mut() {
            Some(r) if (g.origin.1 - r[0].origin.1).abs() < 0.3 * g.size.max(r[0].size) => r.push(g),
            _ => rows.push(vec![g]),
        }
    }

    let mut lines = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
        let mut words: Vec<Word> = Vec::new();
        let mut prev_x1: Option<f32> = None;
        let mut split_next = false;
        for g in row {
            if g.ch.trim().is_empty() {
                split_next = true;
                continue;
            }
            let gap = prev_x1.map(|x| g.bbox.x0 - x).unwrap_or(f32::MAX);
            if split_next || gap > WORD_GAP * g.size || words.is_empty() {
                words.push(Word { text: String::new(), bbox: g.bbox, size: g.size, bold: true });
            }
            let w = words.last_mut().unwrap();
            w.text.push_str(&g.ch);
            w.bbox = union(w.bbox, g.bbox);
            w.bold &= g.bold;
            prev_x1 = Some(g.bbox.x1);
            split_next = false;
        }
        if !words.is_empty() {
            let baseline = words.iter().map(|w| w.bbox.y1).fold(0.0, f32::max);
            lines.push(Line { baseline, words });
        }
    }
    lines
}

pub fn union(a: BBox, b: BBox) -> BBox {
    BBox { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) }
}

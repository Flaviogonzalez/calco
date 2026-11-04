//! Mide el corte de palabras por geometría contra los espacios reales del PDF.
//!
//!   cargo run --release -p layout --example wordgap -- <store> <document.ready.jsonl> [cada N páginas]
//!
//! Toma páginas nativas con espacios, les quita los espacios y compara las palabras que
//! salen solo por geometría con las que separan los espacios: precisión y cobertura de los
//! cortes, sin anotar nada a mano. Solo cuentan los cortes dentro del texto (hueco menor a
//! 0,6 × tamaño): más lejos son celdas o columnas, que se separan sin espacio.

use ir::{BBox, SurfaceGeometry};
use std::collections::BTreeMap;

type Words = Vec<(String, BBox, f32)>;

/// Cortes por posición (en caracteres de la línea sin espacios), con el hueco relativo si
/// se conoce.
fn cuts(words: &Words) -> (String, BTreeMap<usize, f32>) {
    let mut at = 0;
    let mut out = BTreeMap::new();
    for pair in words.windows(2) {
        at += pair[0].0.chars().count();
        out.insert(at, (pair[1].1.x0 - pair[0].1.x1) / pair[0].2.max(pair[1].2));
    }
    (words.iter().map(|w| w.0.as_str()).collect(), out)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let every: usize = args.get(2).map_or(20, |a| a.parse().unwrap());
    let (mut tp, mut fp, mut fneg, mut pages, mut lines) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for (i, p) in layout::drawn_surfaces(&store, std::path::Path::new(&args[1])).into_iter().enumerate() {
        if i % every != 0 || p.passed {
            continue;
        }
        let g: SurfaceGeometry = store.get_json(&p.geometry).unwrap();
        let spaces = g.glyphs.iter().filter(|x| x.text.trim().is_empty()).count();
        if spaces * 20 < g.glyphs.len() {
            continue; // sin espacios reales no hay contra qué comparar
        }
        let mut stripped = g.clone();
        stripped.glyphs.retain(|x| !x.text.trim().is_empty());
        let truth = layout::debug_words(&g, true);
        let got = layout::debug_words(&stripped, false);
        if truth.len() != got.len() {
            continue;
        }
        pages += 1;
        for (t, s) in truth.iter().zip(&got) {
            let (ta, tc) = cuts(t);
            let (sa, sc) = cuts(s);
            if ta != sa {
                continue;
            }
            lines += 1;
            // Un corte que la geometría no hizo está dentro de una palabra: hueco chico.
            let inside = |k: &usize| sc.get(k).is_none_or(|&gap| gap < 0.6);
            tp += tc.keys().filter(|k| sc.contains_key(k) && inside(k)).count();
            fp += sc.keys().filter(|k| !tc.contains_key(k) && inside(k)).count();
            fneg += tc.keys().filter(|k| !sc.contains_key(k)).count();
        }
    }
    let precision = tp as f64 / (tp + fp).max(1) as f64;
    let recall = tp as f64 / (tp + fneg).max(1) as f64;
    println!("{pages} páginas, {lines} líneas: precisión {precision:.4}, cobertura {recall:.4} (cortes de más {fp}, de menos {fneg})");
}

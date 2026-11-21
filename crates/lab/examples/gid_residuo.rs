//! Diagnóstico de `repair_glyph_indices` sobre la geometría cruda guardada: por hoja con
//! glifos de control, cuántos quedan después de reparar y de qué fuentes.
//!
//! cargo run --release -p lab --example gid_residuo -- <store> <ready.jsonl>

use ir::SurfaceGeometry;
use std::collections::BTreeMap;
use std::path::Path;

fn ctl(c: char) -> bool {
    (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r' | '\u{2}')
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let (mut pages, mut clean, mut residual) = (0, 0, BTreeMap::<String, (usize, String)>::new());
    let none = adapter_pdf::CollidedFonts::default();
    let mut moved = BTreeMap::<String, usize>::new();
    for d in lab::drawn(&store, &lab::ready(Path::new(&args[1]))) {
        let mut g: SurfaceGeometry = store.get_json(&d.geometry).unwrap();
        if !g.glyphs.iter().any(|x| x.text.chars().any(ctl)) {
            continue;
        }
        pages += 1;
        let fixed = adapter_pdf::repair_glyph_indices(&mut g) > 0;
        // Solo las hojas que la corrida dejó nativas: ¿a qué patrón pasan ahora?
        if !d.passed {
            let p = adapter_pdf::measure(&g, &none).patterns().join(",");
            *moved.entry(format!("{} → {}", if fixed { "decodificada" } else { "sin decodificar" }, if p.is_empty() { "nativa" } else { p.as_str() })).or_default() += 1;
        }
        let left: Vec<_> = g.glyphs.iter().filter(|x| x.text.chars().any(ctl)).collect();
        if left.is_empty() {
            clean += 1;
        }
        for x in left {
            let e = residual.entry(x.font.clone()).or_default();
            e.0 += 1;
            if e.1.chars().count() < 40 {
                e.1.push_str(&x.text.escape_default().to_string());
            }
        }
    }
    println!("{pages} hojas con glifos de control; {clean} quedan limpias");
    for (k, n) in &moved {
        println!("  {k}: {n}");
    }
    let mut v: Vec<_> = residual.into_iter().collect();
    v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    for (f, (n, s)) in v.iter().take(25) {
        println!("{n:>7}  {f}  {s}");
    }
}

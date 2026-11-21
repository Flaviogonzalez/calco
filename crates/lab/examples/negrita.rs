//! ¿Cuánto cambia la salida con el arreglo de la negrita falsa? Vuelve a normalizar la
//! geometría guardada de las hojas nativas con el `normalize` actual y la compara con la
//! normalización que guardó la corrida. Las palabras que difieren se miden contra el léxico
//! de `adapter-pdf`: si el arreglo es bueno, las nuevas están en el léxico más seguido.
//!
//! cargo run --release -p lab --example negrita -- <store> <ready.jsonl>

use ir::{NormalSurface, SurfaceGeometry};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

fn words(n: &NormalSurface) -> BTreeMap<String, i64> {
    let mut m = BTreeMap::new();
    for w in n.lines.iter().flat_map(|l| &l.words) {
        *m.entry(w.text.clone()).or_default() += 1;
    }
    m
}

fn key(w: &str) -> String {
    w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let lex: HashSet<&str> = include_str!("../../adapter-pdf/data/lexico.txt").lines().collect();
    let (mut pages, mut changed, mut docs) = (0usize, 0usize, HashSet::new());
    let (mut gone, mut came) = (BTreeMap::<String, i64>::new(), BTreeMap::<String, i64>::new());
    for d in lab::drawn(&store, &lab::ready(Path::new(&args[1]))) {
        if d.passed {
            continue;
        }
        let Some(h) = d.normalized else { continue };
        pages += 1;
        let old: NormalSurface = store.get_json(&h).unwrap();
        let g: SurfaceGeometry = store.get_json(&d.geometry).unwrap();
        let new = normalize::surface(&g);
        let (a, b) = (words(&old), words(&new));
        if a == b {
            continue;
        }
        changed += 1;
        docs.insert(d.origin);
        for (w, n) in &a {
            let k = n - b.get(w).copied().unwrap_or(0);
            if k > 0 {
                *gone.entry(w.clone()).or_default() += k;
            }
        }
        for (w, n) in &b {
            let k = n - a.get(w).copied().unwrap_or(0);
            if k > 0 {
                *came.entry(w.clone()).or_default() += k;
            }
        }
    }
    let rate = |m: &BTreeMap<String, i64>| {
        let t: i64 = m.values().sum();
        let h: i64 = m.iter().filter(|(w, _)| lex.contains(key(w).as_str())).map(|(_, n)| n).sum();
        (h, t)
    };
    let (hg, tg) = rate(&gone);
    let (hc, tc) = rate(&came);
    println!("{pages} hojas nativas; {changed} cambian, en {} documentos", docs.len());
    println!("palabras que se van: {tg} (en el léxico {hg}, {:.1}%)", 100.0 * hg as f64 / tg.max(1) as f64);
    println!("palabras que llegan: {tc} (en el léxico {hc}, {:.1}%)", 100.0 * hc as f64 / tc.max(1) as f64);
    let top = |m: &BTreeMap<String, i64>| {
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        v.iter().take(25).map(|(w, n)| format!("{w}×{n}")).collect::<Vec<_>>().join(" ")
    };
    println!("\nlas que más se van: {}", top(&gone));
    println!("\nlas que más llegan: {}", top(&came));
    // Para ver regresiones: las que llegan y no son palabras conocidas.
    let unknown: BTreeMap<String, i64> = came.iter().filter(|(w, _)| !lex.contains(key(w).as_str())).map(|(w, n)| (w.clone(), *n)).collect();
    println!("\nlas que llegan fuera del léxico: {}", top(&unknown));
}

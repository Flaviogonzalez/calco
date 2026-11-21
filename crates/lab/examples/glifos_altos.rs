//! Caracteres fuera de ASCII que no son letras del español, en las palabras de hojas nativas de
//! ciertos documentos: lo que `gid::repair` todavía no decodifica (`Ë` por `Í`, `±` por `–`).
//!
//! cargo run --release -p lab --example glifos_altos -- <store> <ready.jsonl> <prefijo>...

use ir::NormalSurface;
use std::collections::BTreeMap;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let ok = "áéíóúñüÁÉÍÓÚÑÜ";
    let mut m = BTreeMap::<char, (usize, Vec<String>)>::new();
    for d in lab::drawn(&store, &lab::ready(Path::new(&args[1]))) {
        let o = d.origin.to_string();
        if d.passed || !args[2..].iter().any(|p| o.starts_with(p.as_str())) {
            continue;
        }
        let n: NormalSurface = store.get_json(&d.normalized.unwrap()).unwrap();
        for w in n.lines.iter().flat_map(|l| &l.words) {
            for c in w.text.chars().filter(|c| *c as u32 >= 0x80 && !ok.contains(*c)) {
                let e = m.entry(c).or_default();
                e.0 += 1;
                if e.1.len() < 6 && !e.1.contains(&w.text) {
                    e.1.push(w.text.clone());
                }
            }
        }
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    for (c, (n, ej)) in v {
        println!("{c} U+{:04X} (índice {}) ×{n}: {}", c as u32, c as u32, ej.join("  "));
    }
}

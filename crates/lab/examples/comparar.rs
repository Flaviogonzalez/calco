//! Compara dos corridas del engine sobre los mismos PDFs (por ejemplo, el backend base y el
//! integrado con los arreglos): hojas, hojas vacías, hojas con OCR, palabras y proporción de
//! palabras del léxico, en total y en las hojas que cambiaron.
//!
//! El léxico sale de las hojas nativas de la corrida A, que son las mismas en las dos.
//!
//! cargo run --release -p lab --example comparar -- <store A> <ready A> <store B> <ready B>

use ir::NormalSurface;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

fn lexical(w: &str) -> Option<String> {
    let t = w.trim_matches(|c: char| !c.is_alphanumeric());
    (t.chars().count() >= 3 && t.chars().all(char::is_alphabetic)).then(|| t.to_lowercase())
}

#[derive(Default, Debug, Clone, Copy)]
struct Page {
    words: usize,
    hit: usize,
    letters: usize,
    ocr: bool,
}

fn pages(store: &store::Store, ready: &Path, lex: Option<&HashSet<String>>, freq: &mut BTreeMap<String, usize>) -> HashMap<(String, u32), Page> {
    let mut out = HashMap::new();
    for d in lab::drawn(store, &lab::ready(ready)) {
        let n: NormalSurface = store.get_json(&d.normalized.unwrap()).unwrap();
        let mut p = Page { ocr: d.passed, ..Default::default() };
        for w in n.lines.iter().flat_map(|l| &l.words) {
            p.words += 1;
            if let Some(k) = lexical(&w.text) {
                p.letters += 1;
                match lex {
                    Some(lex) => p.hit += lex.contains(&k) as usize,
                    None if !d.passed => *freq.entry(k).or_default() += 1,
                    None => {}
                }
            }
        }
        out.insert((d.origin.to_string(), d.surface), p);
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (sa, sb) = (store::Store::open(&args[0]).unwrap(), store::Store::open(&args[2]).unwrap());
    let mut freq = BTreeMap::new();
    pages(&sa, Path::new(&args[1]), None, &mut freq);
    let lex: HashSet<String> = freq.into_iter().filter(|(_, n)| *n >= 2).map(|(k, _)| k).collect();
    let mut none = BTreeMap::new();
    let a = pages(&sa, Path::new(&args[1]), Some(&lex), &mut none);
    let b = pages(&sb, Path::new(&args[3]), Some(&lex), &mut none);
    let rate = |h: usize, t: usize| h as f64 / t.max(1) as f64;
    let report = |name: &str, ps: &HashMap<(String, u32), Page>| {
        let n = ps.len();
        let empty = ps.values().filter(|p| p.words == 0).count();
        let ocr = ps.values().filter(|p| p.ocr).count();
        let (w, h, l) = ps.values().fold((0, 0, 0), |a, p| (a.0 + p.words, a.1 + p.hit, a.2 + p.letters));
        let (oh, ol) = ps.values().filter(|p| p.ocr).fold((0, 0), |a, p| (a.0 + p.hit, a.1 + p.letters));
        println!("{name}: {n} hojas, {empty} vacías, {ocr} con OCR, {w} palabras; léxico {:.4} (en las de OCR {:.4})", rate(h, l), rate(oh, ol));
    };
    println!("léxico: {} palabras", lex.len());
    report("A", &a);
    report("B", &b);
    // Hojas que cambiaron.
    let (mut better, mut worse, mut filled) = (Vec::new(), Vec::new(), 0);
    for (k, pa) in &a {
        let Some(pb) = b.get(k) else { continue };
        if pa.words == 0 && pb.words > 0 {
            filled += 1;
        }
        let (ra, rb) = (rate(pa.hit, pa.letters), rate(pb.hit, pb.letters));
        if pb.letters >= 20 && rb > ra + 0.1 {
            better.push((k.clone(), ra, rb));
        } else if pa.letters >= 20 && ra > rb + 0.1 {
            worse.push((k.clone(), ra, rb));
        }
    }
    println!("\nhojas vacías en A que B llenó: {filled}");
    println!("hojas que mejoran ≥ 0,1 de léxico: {}; que empeoran: {}", better.len(), worse.len());
    worse.sort_by(|x, y| (y.1 - y.2).total_cmp(&(x.1 - x.2)));
    for ((o, s), ra, rb) in worse.iter().take(10) {
        println!("  empeora {}… hoja {s:>3}  {ra:.2} → {rb:.2}", &o[..16]);
    }
}

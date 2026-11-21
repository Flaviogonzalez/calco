//! ¿Cuántas hojas nativas traen texto con el índice de glifo en lugar del carácter? Una fuente
//! TrueType sin `ToUnicode` cuyos glifos siguen el orden estándar de Mac da GID = unicode − 29:
//! el espacio sale como U+0003, los dígitos como U+0013…U+001C, la "p" como "S". Un carácter de
//! control en el texto de un glifo nunca es legítimo, así que es la señal. La sonda decodifica
//! esas palabras (c + 29, con las tildes del orden Mac) y mide cuántas caen en el léxico.
//!
//! cargo run --release -p lab --example desplazado -- <store> <ready.jsonl>

use ir::NormalSurface;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

fn key(w: &str) -> Option<String> {
    let t = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    (t.chars().count() >= 3 && t.chars().all(char::is_alphabetic)).then_some(t)
}

/// GID 98…126 del orden estándar de Mac (los que siguen a `asciitilde`).
const MAC: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü";

/// El índice es el carácter que entrega pdfium: 3…97 es ASCII corrido en 29, 98…126 las tildes.
fn decode(c: char) -> char {
    match c as u32 {
        3..=97 => char::from_u32(c as u32 + 29).unwrap(),
        g @ 98..=126 => MAC.chars().nth((g - 98) as usize).unwrap(),
        _ => c,
    }
}

fn is_gid(c: char) -> bool {
    (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r' | '\u{2}')
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let lex: HashSet<&str> = include_str!("../../adapter-pdf/data/lexico.txt").lines().collect();
    let (mut pages, mut hit) = (0usize, Vec::new());
    let mut docs = BTreeMap::<String, usize>::new();
    let (mut tot_dec, mut tot_lex) = (0usize, 0usize);
    let mut clases = [(0usize, 0usize); 3];
    let mut otras = Vec::new();
    for d in lab::drawn(&store, &lab::ready(Path::new(&args[1]))) {
        if d.passed {
            continue;
        }
        let Some(h) = d.normalized else { continue };
        pages += 1;
        let n: NormalSurface = store.get_json(&h).unwrap();
        let tainted: Vec<&str> = n.lines.iter().flat_map(|l| &l.words).map(|w| w.text.as_str()).filter(|t| t.chars().any(is_gid)).collect();
        if tainted.len() < 3 {
            continue;
        }
        // Decodificada, la palabra cruda se parte en los espacios que reaparecen.
        let dec: Vec<String> = tainted.iter().flat_map(|t| t.chars().map(decode).collect::<String>().split(' ').map(str::to_string).collect::<Vec<_>>()).collect();
        let ks: Vec<String> = dec.iter().filter_map(|w| key(w)).collect();
        let l = ks.iter().filter(|k| lex.contains(k.as_str())).count();
        tot_dec += ks.len();
        tot_lex += l;
        let o = d.origin.to_string()[..16].to_string();
        *docs.entry(o.clone()).or_default() += 1;
        if std::env::var("MOSTRAR").is_ok() && hit.len() < 3 {
            println!("{o}…/{}: {}", d.surface, dec.iter().take(40).cloned().collect::<Vec<_>>().join(" "));
        }
        hit.push((tainted.len(), ks.len(), l, o.clone(), d.surface));
        let r = l as f64 / ks.len().max(1) as f64;
        let c = if ks.len() < 10 { 0 } else if r >= 0.5 { 1 } else { 2 };
        clases[c].0 += 1;
        clases[c].1 += ks.len();
        if c == 2 && otras.len() < 8 {
            otras.push(format!("{o}…/{} ({:.2}): {}", d.surface, r, dec.iter().take(12).cloned().collect::<Vec<_>>().join(" ")));
        }
    }
    println!("{pages} hojas nativas; {} con texto en índices de glifo, en {} documentos", hit.len(), docs.len());
    println!("decodificadas: {tot_dec} palabras con letras, en el léxico {tot_lex} ({:.1}%)", 100.0 * tot_lex as f64 / tot_dec.max(1) as f64);
    for (nombre, (h, w)) in ["pocas palabras (< 10)", "decodificable (léxico ≥ 0.5)", "otro orden (léxico < 0.5)"].iter().zip(clases) {
        println!("  {nombre}: {h} hojas, {w} palabras");
    }
    for o in &otras {
        println!("    {o}");
    }
}

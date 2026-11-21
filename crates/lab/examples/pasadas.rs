//! Hojas pasadas por OCR, por documento: `pasadas <store> <ready.jsonl> [prefijo...]`.

use std::collections::BTreeMap;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let mut m = BTreeMap::<String, (usize, usize)>::new();
    for d in lab::drawn(&store, &lab::ready(Path::new(&args[1]))) {
        let o = d.origin.to_string()[..16].to_string();
        if args.len() > 2 && !args[2..].iter().any(|p| o.starts_with(p.as_str())) {
            continue;
        }
        let e = m.entry(o).or_default();
        e.0 += 1;
        e.1 += d.passed as usize;
    }
    for (o, (n, p)) in m {
        println!("{o}… {p:>4} de {n:>4} pasadas");
    }
}

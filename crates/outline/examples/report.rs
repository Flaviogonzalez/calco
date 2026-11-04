//! Corre las reglas sobre documentos ya reconstruidos y muestra la jerarquía que sale.
//!
//! ```sh
//! cargo run -p outline --example report -- <store> <document.ready.jsonl> [--without regla]... [-v]
//! ```
//!
//! Olvida la jerarquía guardada (el título y los subtítulos vuelven al principio, y todo
//! encabezado queda sin nivel) y la recalcula, así que sirve para comparar reglas sin volver
//! a correr el pipeline. Con `-v`, una línea por documento con el título, los subtítulos y
//! los niveles con sus tamaños.

use ir::{Block, Document, Hash, Heading, Meta, TextBlock};
use outline::{Declarations, Rules};
use std::collections::BTreeMap;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().position(|a| a == "-v").map(|i| args.remove(i)).is_some();
    let mut rules = Rules::standard();
    while let Some(i) = args.iter().position(|a| a == "--without") {
        let name = args.remove(i + 1);
        args.remove(i);
        rules = rules.without(&name);
    }
    let [store, docs] = &args[..] else {
        eprintln!("uso: report <store> <document.ready.jsonl> [--without regla]... [-v]");
        std::process::exit(2);
    };
    let store = store::Store::open(store).unwrap();
    println!("reglas: {}", rules.names().join(" → "));

    let (mut docs_n, mut titled, mut headings) = (0, 0, 0);
    let mut by_levels: BTreeMap<usize, usize> = BTreeMap::new();
    for line in std::fs::read_to_string(docs).unwrap().lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        let h: Hash = v["document"].as_str().unwrap().parse().unwrap();
        let mut doc: Document = store.get_json(&h).unwrap();
        forget(&mut doc);
        let mut meta = Meta::default();
        let resolved = outline::resolve(&mut doc.blocks, &mut meta, &Declarations::new(), &rules);

        let subtitles = meta.subtitle.as_ref().map_or(0, |s| s.text.lines().count());
        let mut levels: BTreeMap<u8, (usize, f32, f32)> = BTreeMap::new();
        for c in &resolved.outline.candidates {
            if let Some(outline::Role::Heading(l)) = c.role {
                headings += 1;
                let e = levels.entry(l).or_insert((0, f32::MAX, 0.0));
                e.0 += 1;
                e.1 = e.1.min(c.size);
                e.2 = e.2.max(c.size);
            }
        }
        docs_n += 1;
        titled += meta.title.is_some() as usize;
        *by_levels.entry(levels.len()).or_default() += 1;
        if verbose {
            let lv: Vec<String> = levels.iter().map(|(l, (n, lo, hi))| format!("h{l}×{n} [{lo}-{hi}]")).collect();
            let t: String = meta.title.as_ref().map_or(String::new(), |t| t.text.replace('\n', " / ")).chars().take(60).collect();
            println!("{}  título {t:?} + {subtitles} subt.  {}", &h.to_string()[4..12], lv.join("  "));
        }
    }
    println!("{docs_n} documentos, {titled} con título; {headings} encabezados");
    println!("documentos por cantidad de niveles: {}", by_levels.iter().map(|(k, n)| format!("{k}: {n}")).collect::<Vec<_>>().join(", "));
}

/// El título y los subtítulos vuelven al principio como encabezados, y todo encabezado queda
/// sin nivel: nada declarado.
fn forget(doc: &mut Document) {
    let back = |t: &ir::Text| Block::Heading(Heading { level: 0, body: TextBlock { runs: t.runs.clone(), ..TextBlock::plain(t.text.clone(), "", Default::default(), Default::default(), t.source.clone()) } });
    let cover: Vec<Block> = doc.meta.title.iter().chain(doc.meta.subtitle.iter()).map(back).collect();
    doc.blocks.splice(0..0, cover);
    for b in &mut doc.blocks {
        if let Block::Heading(h) = b {
            h.level = 0;
        }
    }
}

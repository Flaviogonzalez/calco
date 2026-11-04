//! Los tramos de glifos más chicos que su línea, para calibrar la detección de índices:
//!
//!   cargo run --release -p layout --example scripts -- <store> <document.ready.jsonl> [máximo]
//!
//! Una línea por tramo: la palabra, el tamaño del tramo y el de la línea, cuánto se aleja su
//! pie del de la línea (positivo = más arriba) y si va pegado a lo anterior de su palabra.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let max: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(60);
    let mut shown = 0;
    for p in layout::drawn_surfaces(&store, std::path::Path::new(&args[1])) {
        let g: ir::SurfaceGeometry = store.get_json(&p.geometry).unwrap();
        for (word, seg, seg_size, line_size, rise, attached) in layout::debug_small_segments(&g) {
            println!("{}#{} {word:?} [{seg:?}] {seg_size:.1}/{line_size:.1} sube {rise:.1} {}", &p.origin.to_string()[4..12], p.surface + 1, if attached { "pegado" } else { "suelto" });
            shown += 1;
            if shown >= max {
                return;
            }
        }
    }
}

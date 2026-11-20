//! Cuántas palabras de OCR cambia la limpieza de puntos guía en una corrida del engine, con
//! ejemplos. cargo run --release -p normalize --example guia -- <store> <ready.jsonl>

use ir::{Back, BackReady, Surface, SurfaceGeometry};
use std::io::BufRead;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let f = std::io::BufReader::new(std::fs::File::open(&args[1]).unwrap());
    let (mut words, mut cut, mut dropped, mut shown) = (0usize, 0usize, 0usize, 0usize);
    for line in f.lines().map_while(Result::ok) {
        let Ok(r) = serde_json::from_str::<BackReady>(&line) else { continue };
        let back: Back = store.get_json(&r.back).unwrap();
        for s in &back.surfaces {
            let Surface::Drawn { geometry, passes } = s else { continue };
            if passes.is_empty() {
                continue;
            }
            let g: SurfaceGeometry = store.get_json(geometry).unwrap();
            let after = normalize::surface(&g);
            let raw: Vec<&str> = g.glyphs.iter().map(|x| x.text.as_str()).collect();
            let kept: std::collections::HashMap<(i32, i32), &str> = after.lines.iter().flat_map(|l| &l.words).map(|w| ((w.bbox.x0 as i32), (w.bbox.y0 as i32))).zip(after.lines.iter().flat_map(|l| &l.words).map(|w| w.text.as_str())).collect();
            words += raw.len();
            for gl in &g.glyphs {
                if !gl.text.contains("....") {
                    continue;
                }
                match kept.get(&(gl.bbox.x0 as i32, gl.bbox.y0 as i32)) {
                    Some(t) if *t == gl.text => {}
                    Some(t) => {
                        cut += 1;
                        if shown < 15 {
                            shown += 1;
                            println!("  {:<45} → {t}", gl.text);
                        }
                    }
                    None => dropped += 1,
                }
            }
        }
    }
    println!("palabras de OCR: {words}; recortadas: {cut}; descartadas (toda guía): {dropped}");
}

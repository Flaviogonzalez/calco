//! Layout de cada superficie de una corrida ya guardada (sus `document.ready` en JSONL), en
//! paralelo, con métricas que salen solo de la geometría.
//!
//!   cargo run --release -p layout --example corpus -- <store> <document.ready.jsonl> <salida.jsonl>
//!
//! "Importes sueltos": números con separador de miles fuera de toda tabla. Un balance con
//! muchos es una tabla que no se detectó. "Celdas mezcladas": celdas de valores con dos
//! importes o más, que son columnas mal resueltas.

use ir::{Block, SurfaceGeometry};
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

fn amount(s: &str) -> bool {
    let core = s.trim_matches(|c| c == '(' || c == ')' || c == '-');
    core.len() >= 5 && (core.contains('.') || core.contains(',')) && ir::token::is_quantity(s)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let pages = layout::drawn_surfaces(&store, std::path::Path::new(&args[1]));
    let out = Mutex::new(std::io::BufWriter::new(std::fs::File::create(&args[2]).unwrap()));
    let next = AtomicUsize::new(0);
    let started = std::time::Instant::now();
    let jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(p) = pages.get(i) else { break };
                    let g: SurfaceGeometry = store.get_json(&p.geometry).unwrap();
                    let t = std::time::Instant::now();
                    let l = layout::layout(&g, p.surface, &layout::Profile::default());
                    let micros = t.elapsed().as_micros();
                    let (mut tables, mut rows, mut headings, mut paragraphs, mut figures, mut rotated) = (0, 0, 0, 0, 0, 0);
                    let mut loose = 0;
                    let mut in_tables = 0;
                    // Celdas con dos importes o más: columnas mal resueltas.
                    let mut merged = 0;
                    for b in &l.blocks {
                        match b {
                            Block::Table(t) => {
                                tables += 1;
                                rows += t.rows.len();
                                for c in t.rows.iter().flat_map(|r| r.cells.iter().filter(|c| c.col > 0)) {
                                    let n = c.text.split_whitespace().filter(|w| amount(w)).count();
                                    in_tables += n;
                                    merged += (n >= 2) as usize;
                                }
                            }
                            Block::Heading(h) => {
                                headings += 1;
                                loose += h.body.text.split_whitespace().filter(|w| amount(w)).count();
                            }
                            Block::Paragraph(t) => {
                                paragraphs += 1;
                                rotated += t.angle.is_some() as usize;
                                loose += t.text.split_whitespace().filter(|w| amount(w)).count();
                            }
                            Block::List(l) => {
                                paragraphs += l.items.len();
                                loose += l.items.iter().map(|i| ir::plain(i).split_whitespace().filter(|w| amount(w)).count()).sum::<usize>();
                            }
                            Block::Figure(_) => figures += 1,
                            // Los huecos son del documento, no de una hoja.
                            Block::Rule { .. } | Block::Gap { .. } => {}
                        }
                    }
                    let ocr = p.passed;
                    let rec = serde_json::json!({
                        "pdf": p.origin, "page": p.surface, "layout_hash": ir::Hash::of(serde_json::to_string(&l).unwrap().as_bytes()),
                        "ocr": ocr, "tables": tables, "rows": rows, "headings": headings, "paragraphs": paragraphs,
                        "figures": figures, "rotated": rotated, "amounts_in_tables": in_tables, "amounts_loose": loose, "merged_cells": merged, "micros": micros,
                    });
                    writeln!(out.lock().unwrap(), "{rec}").unwrap();
                }
            });
        }
    });
    eprintln!("{} páginas en {:.1?} con {jobs} hilos", pages.len(), started.elapsed());
}

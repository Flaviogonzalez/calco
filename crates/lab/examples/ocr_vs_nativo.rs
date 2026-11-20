//! Experimento: ¿qué tan buena es la salida normalizada cuando viene de OCR?
//!
//! Verdad gratis: las hojas nativas ya tienen el texto exacto. Se renderizan a 300 dpi, se
//! pasan por el mismo Tesseract que usa el engine, se normalizan igual, y se compara palabra
//! por palabra contra la normalización del texto nativo (emparejando por solapamiento de
//! cajas). Se mide en general, en los importes (lo que importa en un balance) y por franja de
//! confianza: si la confianza de Tesseract sirve para decidir qué palabras revisar.
//!
//! cargo run --release -p lab --example ocr_vs_nativo -- <store> <ready.jsonl> [cada] [hilos]

use adapter_pdf::{PageRenderer, TesseractConfig};
use ir::{BBox, NormalSurface, NormalWord, SurfaceGeometry};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

fn iou(a: &BBox, b: &BBox) -> f32 {
    let w = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0);
    let h = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0);
    let i = w * h;
    i / (a.area() + b.area() - i).max(1e-3)
}

/// Un importe: dígitos con separadores de miles, quizás entre paréntesis o con signo.
fn is_amount(s: &str) -> bool {
    let t = s.trim_matches(|c| "()$-".contains(c));
    t.chars().filter(|c| c.is_ascii_digit()).count() >= 4 && t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',')
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + (a[i - 1] != b[j - 1]) as usize);
        }
        prev = cur;
    }
    prev[b.len()]
}

#[derive(Default)]
struct Tally {
    native_words: usize,
    matched: usize,
    exact: usize,
    amounts: usize,
    amounts_exact: usize,
    chars: usize,
    char_errors: usize,
    /// Por franja de confianza (décimas): (palabras OCR emparejadas, exactas).
    by_conf: BTreeMap<u32, (usize, usize)>,
    /// Importes con confianza ≥ 0.8 que salieron mal: el error peligroso.
    confident_wrong_amounts: usize,
    ocr_words: usize,
    ocr_unmatched: usize,
    examples: Vec<(String, String, f32)>,
}

fn compare(native: &NormalSurface, ocr: &NormalSurface, t: &mut Tally) {
    let nw: Vec<&NormalWord> = native.lines.iter().filter(|l| l.angle == 0.0).flat_map(|l| &l.words).collect();
    let ow: Vec<&NormalWord> = ocr.lines.iter().filter(|l| l.angle == 0.0).flat_map(|l| &l.words).collect();
    t.ocr_words += ow.len();
    let mut used = vec![false; ow.len()];
    for n in &nw {
        t.native_words += 1;
        let amount = is_amount(&n.text);
        t.amounts += amount as usize;
        t.chars += n.text.chars().count();
        let best = ow.iter().enumerate().map(|(i, o)| (i, iou(&n.bbox, &o.bbox))).filter(|(_, v)| *v > 0.3).max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((i, _)) = best else {
            t.char_errors += n.text.chars().count();
            continue;
        };
        used[i] = true;
        let o = ow[i];
        t.matched += 1;
        let ok = o.text == n.text;
        t.exact += ok as usize;
        t.char_errors += levenshtein(&n.text, &o.text);
        if amount {
            t.amounts_exact += ok as usize;
            if !ok && o.confidence >= 0.8 {
                t.confident_wrong_amounts += 1;
                if t.examples.len() < 15 {
                    t.examples.push((n.text.clone(), o.text.clone(), o.confidence));
                }
            }
        }
        let e = t.by_conf.entry((o.confidence * 10.0).floor().min(9.0) as u32).or_default();
        e.0 += 1;
        e.1 += ok as usize;
    }
    t.ocr_unmatched += used.iter().filter(|u| !**u).count();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let ready = lab::ready(Path::new(&args[1]));
    let every: usize = args.get(2).map_or(25, |a| a.parse().unwrap());
    let threads: usize = args.get(3).map_or(8, |a| a.parse().unwrap());
    let lib = adapter_pdf::load_pdfium().expect("pdfium");
    let cfg = TesseractConfig::discover("spa").expect("tesseract");
    let dpi = cfg.dpi();
    let renderer = PageRenderer::new(&lib);
    let pages: Vec<_> = lab::drawn(&store, &ready).into_iter().enumerate().filter(|(i, d)| i % every == 0 && !d.passed && d.normalized.is_some()).map(|(_, d)| d).collect();
    eprintln!("{} hojas nativas, {} dpi, {threads} hilos", pages.len(), dpi);

    // El render pasa por el mutex de pdfium: en serie. Tesseract, en paralelo.
    let tally = Mutex::new(Tally::default());
    let started = std::time::Instant::now();
    let (tx, rx) = std::sync::mpsc::sync_channel::<(NormalSurface, Vec<u8>)>(threads);
    let rx = Mutex::new(rx);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let (rx, tally, cfg) = (&rx, &tally, &cfg);
            scope.spawn(move || loop {
                let Ok((native, pgm)) = rx.lock().unwrap().recv() else { return };
                let Ok(words) = cfg.read(pgm) else { continue };
                let mut g = SurfaceGeometry::new(native.width, native.height);
                g.glyphs = words;
                let ocr = normalize::surface(&g);
                compare(&native, &ocr, &mut tally.lock().unwrap());
            });
        }
        for (k, d) in pages.iter().enumerate() {
            let native: NormalSurface = store.get_json(&d.normalized.unwrap()).unwrap();
            let Ok(img) = renderer.render(d.origin, || store.get(&d.origin).map_err(|e| e.to_string()), d.surface, dpi as f32 / 72.0) else { continue };
            let mut pgm = format!("P5\n{} {}\n255\n", img.width, img.height).into_bytes();
            pgm.extend(img.pixels.chunks_exact(3).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8));
            tx.send((native, pgm)).unwrap();
            if k % 20 == 0 {
                eprintln!("  … {k} hojas, {:.0?}", started.elapsed());
            }
        }
        drop(tx);
    });
    let t = tally.into_inner().unwrap();
    let pct = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
    println!("{} hojas nativas pasadas por OCR en {:.0?}", pages.len(), started.elapsed());
    println!("palabras nativas: {}  emparejadas con OCR: {:.2}%  exactas (del total): {:.2}%  exactas (de las emparejadas): {:.2}%", t.native_words, pct(t.matched, t.native_words), pct(t.exact, t.native_words), pct(t.exact, t.matched));
    println!("tasa de error por carácter: {:.2}%", pct(t.char_errors, t.chars));
    println!("importes: {}  exactos: {:.2}%  mal con confianza ≥ 0.8: {} ({:.2}% de los importes)", t.amounts, pct(t.amounts_exact, t.amounts), t.confident_wrong_amounts, pct(t.confident_wrong_amounts, t.amounts));
    println!("palabras de OCR sin pareja nativa (inventadas o partidas distinto): {} de {} ({:.2}%)", t.ocr_unmatched, t.ocr_words, pct(t.ocr_unmatched, t.ocr_words));
    println!("\nexactitud por confianza de Tesseract:");
    for (b, (n, ok)) in &t.by_conf {
        println!("  [{:.1}, {:.1})  {n:>7} palabras  {:.2}% exactas", *b as f32 / 10.0, (*b + 1) as f32 / 10.0, pct(*ok, *n));
    }
    println!("\nimportes mal leídos con confianza alta (nativo → OCR):");
    for (n, o, c) in &t.examples {
        println!("  {n:>16} → {o:<16} {c:.2}");
    }
}

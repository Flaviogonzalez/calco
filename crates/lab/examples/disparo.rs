//! Experimento: ¿cuántas hojas sin texto se quedan sin OCR por los umbrales del disparo?
//!
//! `no_text_layer` (adapter-pdf, measure.rs) se activa si una hoja tiene menos de 20 glifos y
//! además una imagen que cubre más de la mitad de la hoja o 40 trazos o más. El censo
//! encontró un documento de 15 hojas escaneadas con la imagen al 49,6% de la hoja: quedaron
//! sin texto. Acá se buscan las hojas que hoy no disparan pero tienen tinta (alguna imagen o
//! algunos trazos), se les pasa el OCR y se mide si sale texto de verdad (palabras del léxico
//! de la muestra) o basura.
//!
//! cargo run --release -p lab --example disparo -- <store> <ready.jsonl>

use adapter_pdf::{CollidedFonts, PageRenderer, TesseractConfig, measure};
use ir::{NormalSurface, SurfaceGeometry};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

fn lexical(w: &str) -> Option<String> {
    let t = w.trim_matches(|c: char| !c.is_alphanumeric());
    (t.chars().count() >= 3 && t.chars().all(char::is_alphabetic)).then(|| t.to_lowercase())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let ready = lab::ready(Path::new(&args[1]));
    let drawn = lab::drawn(&store, &ready);
    let mut freq: BTreeMap<String, usize> = BTreeMap::new();
    for d in drawn.iter().filter(|d| !d.passed) {
        let n: NormalSurface = store.get_json(&d.normalized.unwrap()).unwrap();
        for w in n.lines.iter().flat_map(|l| &l.words) {
            if let Some(k) = lexical(&w.text) {
                *freq.entry(k).or_default() += 1;
            }
        }
    }
    let lex: HashSet<String> = freq.into_iter().filter(|(_, n)| *n >= 2).map(|(k, _)| k).collect();

    let lib = adapter_pdf::load_pdfium().expect("pdfium");
    let cfg = TesseractConfig::discover("spa").expect("tesseract");
    let renderer = PageRenderer::new(&lib);
    let none = CollidedFonts::default();
    // (categoría, hojas, palabras, palabras del léxico, palabras de letras)
    let mut by: BTreeMap<String, (usize, usize, usize, usize)> = BTreeMap::new();
    for d in drawn.iter().filter(|d| !d.passed) {
        let g: SurfaceGeometry = store.get_json(&d.geometry).unwrap();
        let m = measure(&g, &none);
        if m.glyphs >= 20 {
            continue;
        }
        let kind = if m.image_cover > 0.5 || m.strokes >= 40 {
            continue; // ya dispara (y si está acá sin OCR, falló el OCR: no es este caso)
        } else if m.image_cover > 0.25 {
            "imagen 25-50%"
        } else if m.image_cover > 0.02 {
            "imagen 2-25%"
        } else if m.strokes >= 10 {
            "10-39 trazos"
        } else if m.strokes > 0 || !g.fills.is_empty() || !g.images.is_empty() {
            "poca tinta"
        } else {
            "en blanco"
        };
        let e = by.entry(kind.to_string()).or_default();
        e.0 += 1;
        if kind == "en blanco" {
            continue;
        }
        let Ok(img) = renderer.render(d.origin, || store.get(&d.origin).map_err(|e| e.to_string()), d.surface, cfg.dpi() as f32 / 72.0) else { continue };
        let mut pgm = format!("P5\n{} {}\n255\n", img.width, img.height).into_bytes();
        pgm.extend(img.pixels.chunks_exact(3).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8));
        let words = cfg.read(pgm).unwrap_or_default();
        let texts: Vec<String> = words.iter().map(|w| w.text.clone()).collect();
        let letters: Vec<String> = texts.iter().filter_map(|w| lexical(w)).collect();
        e.1 += texts.len();
        e.2 += letters.iter().filter(|w| lex.contains(*w)).count();
        e.3 += letters.len();
        println!(
            "{kind:<14} {}… hoja {:>3}  glifos {:>2} imagen {:>4.1}% trazos {:>3} → {} palabras OCR: {}",
            &d.origin.to_string()[..16],
            d.surface,
            m.glyphs,
            100.0 * m.image_cover,
            m.strokes,
            texts.len(),
            texts.iter().take(12).cloned().collect::<Vec<_>>().join(" ")
        );
    }
    println!("\ncategoría       hojas  palabras OCR  proporción en el léxico");
    for (k, (pages, words, hit, letters)) in &by {
        println!("{k:<14} {pages:>6}  {words:>12}  {:.3}", *hit as f64 / (*letters).max(1) as f64);
    }
}

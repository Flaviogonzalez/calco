//! Colisiones del `ToUnicode` de cada fuente, para calibrar `fonts::COLLISION_RATIO`:
//! `cargo run --release -p adapter-pdf --example collisions -- <carpeta|pdf>...`
//!
//! Imprime una línea por fuente con `ToUnicode` (archivo, códigos, colisiones, proporción,
//! nombre). Con `-v`, en los PDFs con alguna fuente que colisiona, además cada página con
//! glifos de esas fuentes y una muestra de su texto según pdfium.

use adapter_pdf::{CollidedFonts, extract, font_maps, load_pdfium, measure};
use std::path::{Path, PathBuf};

fn pdfs(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(p).unwrap().flatten().map(|e| e.path()).collect();
        entries.sort();
        for e in entries {
            pdfs(&e, out);
        }
    } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        out.push(p.to_path_buf());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "-v");
    let mut files = Vec::new();
    for a in args.iter().filter(|a| *a != "-v") {
        pdfs(Path::new(a), &mut files);
    }
    let lib = verbose.then(|| load_pdfium().expect("pdfium"));
    for f in files {
        let bytes = std::fs::read(&f).unwrap();
        let maps = font_maps(&bytes);
        for m in &maps {
            println!("{}\t{}\t{}\t{:.2}\t{}", f.display(), m.codes, m.collided, m.collision_ratio(), m.name);
        }
        let collided = CollidedFonts::from_maps(&maps);
        let (Some(lib), false) = (&lib, collided.is_empty()) else { continue };
        let Ok(doc) = lib.pdfium.load_pdf_from_byte_slice(&bytes, None) else { continue };
        for (i, p) in doc.pages().iter().enumerate() {
            let Ok(g) = extract(&p) else { continue };
            let m = measure(&g, &collided);
            if m.collided > 0 {
                let sample: String = g.glyphs.iter().filter(|x| collided.contains(&x.font)).map(|x| x.text.as_str()).collect::<String>().chars().take(80).collect();
                println!("{}\tpágina {}\t{}/{} glifos\t{sample:?}", f.display(), i + 1, m.collided, m.glyphs);
            }
        }
    }
}

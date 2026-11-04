// Censo del corpus: un registro por PDF y otro por página, con las medidas de patrones.
// Es un observatorio de juguete: solo mide, no decide nada.

use crate::ir;
use pdfium_render::prelude::*;
use serde::Serialize;
use std::io::Write;
use std::path::Path;

#[derive(Serialize)]
struct PdfRecord {
    path: String,
    bytes: u64,
    error: Option<String>,
    pages: usize,
    /// Marcadores %%EOF en los bytes crudos: >1 sugiere revisiones incrementales.
    eofs: usize,
    linearized: bool,
    signatures: usize,
    producer: Option<String>,
    creator: Option<String>,
    tagged: bool,
}

#[derive(Serialize)]
struct PageRecord {
    path: String,
    page: usize,
    chars: usize,
    text_objects: usize,
    chars_per_object: f32,
    /// Glifos sin Unicode útil (0, U+FFFD o área de uso privado).
    unmapped: usize,
    invisible: usize,
    image_cover: f32,
    hrules: usize,
    patterns: Vec<&'static str>,
}

fn count(hay: &[u8], needle: &[u8]) -> usize {
    hay.windows(needle.len()).filter(|w| *w == needle).count()
}

fn tagged(path: &Path) -> bool {
    let Ok(doc) = lopdf::Document::load(path) else { return false };
    doc.catalog().is_ok_and(|c| c.has(b"StructTreeRoot"))
}

pub fn run(pdfium: &Pdfium, root: &str) {
    let mut files = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(root)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
                files.push(p);
            }
        }
    }
    files.sort();

    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("out");
    std::fs::create_dir_all(&out).unwrap();
    let mut pdfs = std::fs::File::create(out.join("census-pdfs.jsonl")).unwrap();
    let mut pages = std::fs::File::create(out.join("census-pages.jsonl")).unwrap();

    for (n, path) in files.iter().enumerate() {
        let raw = std::fs::read(path).unwrap();
        let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        let mut rec = PdfRecord {
            path: rel.clone(),
            bytes: raw.len() as u64,
            error: None,
            pages: 0,
            eofs: count(&raw, b"%%EOF"),
            linearized: count(&raw[..raw.len().min(2048)], b"/Linearized") > 0,
            signatures: 0,
            producer: None,
            creator: None,
            tagged: tagged(path),
        };
        match pdfium.load_pdf_from_byte_slice(&raw, None) {
            Err(e) => rec.error = Some(format!("{e:?}")),
            Ok(doc) => {
                let meta = doc.metadata();
                let tag = |t| meta.get(t).map(|m| m.value().to_string()).filter(|s| !s.trim().is_empty());
                rec.producer = tag(PdfDocumentMetadataTagType::Producer);
                rec.creator = tag(PdfDocumentMetadataTagType::Creator);
                rec.signatures = doc.signatures().len() as usize;
                rec.pages = doc.pages().len() as usize;
                for (i, page) in doc.pages().iter().enumerate() {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| measure(&page)));
                    let Ok(mut pr) = r else { continue };
                    pr.path = rel.clone();
                    pr.page = i + 1;
                    writeln!(pages, "{}", serde_json::to_string(&pr).unwrap()).unwrap();
                }
            }
        }
        writeln!(pdfs, "{}", serde_json::to_string(&rec).unwrap()).unwrap();
        if n % 50 == 0 {
            eprintln!("{n}/{}", files.len());
        }
    }
}

fn measure(page: &PdfPage) -> PageRecord {
    let ir = ir::extract(page);
    let real: Vec<_> = ir.glyphs.iter().filter(|g| !g.generated && !g.ch.trim().is_empty()).collect();
    let chars = real.len();
    let unmapped = real.iter().filter(|g| g.ch.chars().any(|c| c == '\u{FFFD}' || c == '\0' || ('\u{E000}'..='\u{F8FF}').contains(&c))).count();
    let invisible = real.iter().filter(|g| g.render_mode.contains("Invisible")).count();
    let area = ir.width * ir.height;
    let image_cover = (ir.images.iter().map(|b| (b.x1 - b.x0) * (b.y1 - b.y0)).sum::<f32>() / area).min(1.0);
    let cpo = chars as f32 / ir.text_objects.max(1) as f32;

    // Umbrales provisorios: el observatorio los tiene que calibrar.
    let mut patterns = Vec::new();
    if chars < 20 && image_cover > 0.5 {
        patterns.push("no_text_layer");
    }
    if invisible > chars / 2 && chars >= 20 && image_cover > 0.5 {
        patterns.push("invisible_text_over_image");
    }
    if chars >= 50 && cpo < 1.5 {
        patterns.push("loose_glyphs");
    }
    if chars >= 20 && unmapped * 10 > chars {
        patterns.push("unmapped_font");
    }
    PageRecord {
        path: String::new(),
        page: 0,
        chars,
        text_objects: ir.text_objects,
        chars_per_object: cpo,
        unmapped,
        invisible,
        image_cover,
        hrules: ir.rules.iter().filter(|r| r.horizontal).count(),
        patterns,
    }
}

// Sonda: páginas con /Rotate, cajas desplazadas y texto girado en el corpus.

use pdfium_render::prelude::*;

pub fn run(pdfium: &Pdfium, root: &str) {
    let mut files = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(root)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { stack.push(p) } else if p.extension().is_some_and(|x| x == "pdf") { files.push(p) }
        }
    }
    files.sort();
    let (mut pages, mut rotated, mut offset, mut angled_pages) = (0, 0, 0, 0);
    let mut angles = std::collections::BTreeMap::new();
    for f in &files {
        let Ok(doc) = pdfium.load_pdf_from_file(f, None) else { continue };
        for (i, page) in doc.pages().iter().enumerate() {
            pages += 1;
            let rot = page.rotation().unwrap_or(PdfPageRenderRotation::None);
            let media = page.boundaries().media().map(|b| b.bounds).ok();
            let crop = page.boundaries().crop().map(|b| b.bounds).ok();
            let off = media.is_some_and(|m| m.left().value.abs() > 0.5 || m.bottom().value.abs() > 0.5)
                || crop.zip(media).is_some_and(|(c, m)| (c.left().value - m.left().value).abs() > 0.5 || (c.bottom().value - m.bottom().value).abs() > 0.5);
            let Ok(text) = page.text() else { continue };
            let mut page_angles = 0;
            let mut first: Option<(String, PdfRect, f32)> = None;
            for c in text.chars().iter() {
                if c.is_generated().unwrap_or(false) { continue }
                let a = c.angle_degrees().unwrap_or(0.0);
                let k = ((a / 5.0).round() * 5.0) as i32 % 360;
                *angles.entry(k).or_insert(0) += 1;
                if k != 0 { page_angles += 1 }
                if first.is_none() { if let (Some(s), Ok(b)) = (c.unicode_string(), c.loose_bounds()) { first = Some((s, b, a)) } }
            }
            if page_angles > 0 { angled_pages += 1 }
            if rot != PdfPageRenderRotation::None { rotated += 1 }
            if off { offset += 1 }
            if (rot != PdfPageRenderRotation::None || off) && rotated + offset <= 12 {
                println!("{} p{} rot={rot:?} size={:.0}x{:.0} media={:?} crop={:?} angled={page_angles} first={:?}",
                    f.file_name().unwrap().to_string_lossy(), i + 1, page.width().value, page.height().value,
                    media.map(|m| (m.left().value, m.bottom().value, m.right().value, m.top().value)),
                    crop.map(|m| (m.left().value, m.bottom().value, m.right().value, m.top().value)),
                    first.map(|(s, b, a)| (s, b.left().value, b.bottom().value, a)));
            }
        }
    }
    println!("páginas {pages}  con /Rotate {rotated}  con caja desplazada {offset}  con glifos girados {angled_pages}");
    println!("glifos por ángulo (redondeado a 5°): {angles:?}");
}

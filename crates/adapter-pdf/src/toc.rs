//! Los marcadores (`/Outlines`): la única jerarquía que un PDF declara. Muchos PDFs exportados
//! desde un procesador de texto los traen; el resto, no.

use ir::{Region, Toc, TocEntry};
use pdfium_render::prelude::*;

/// Contra marcadores circulares o patológicos.
const MAX_ENTRIES: usize = 10_000;
const MAX_DEPTH: u8 = 32;

/// Los marcadores en orden de lectura del árbol, con su profundidad como nivel y la página a
/// la que llevan como destino.
pub fn toc(doc: &PdfDocument) -> Toc {
    let mut entries = Vec::new();
    if let Some(root) = doc.bookmarks().root() {
        walk(root, 1, &mut entries);
    }
    Toc { entries }
}

fn walk(first: PdfBookmark, level: u8, out: &mut Vec<TocEntry>) {
    let mut next = Some(first);
    while let Some(b) = next {
        if out.len() >= MAX_ENTRIES {
            return;
        }
        if let Some(title) = b.title().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
            out.push(TocEntry { title, level, target: target(&b) });
        }
        if let Some(child) = b.first_child().filter(|_| level < MAX_DEPTH) {
            walk(child, level + 1, out);
        }
        next = b.next_sibling();
    }
}

/// La página de destino, por el destino del marcador o por su acción de ir a una página.
fn target(b: &PdfBookmark) -> Option<Region> {
    let page = b.destination().and_then(|d| d.page_index().ok()).or_else(|| {
        let action = b.action()?;
        let local = action.as_local_destination_action()?;
        local.destination().ok()?.page_index().ok()
    })?;
    Some(Region::Surface { surface: page as u32, bbox: None })
}

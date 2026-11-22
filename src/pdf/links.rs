//! Los vínculos de cada página: las anotaciones `/Link` con una acción `/URI`, leídas con
//! lopdf. pdfium también los enumera, pero su enumeración corrompe el estado de la librería
//! cuando hay varios documentos abiertos a la vez; lopdf ya abre cada PDF para las fuentes.

use lopdf::{Dictionary, Document, Object};

/// `(caja en el espacio de usuario [x0, y0, x1, y1], URL)` de cada vínculo.
pub type Link = ([f32; 4], String);

fn deref<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Object> {
    match o {
        Object::Reference(id) => doc.get_object(*id).ok(),
        o => Some(o),
    }
}

fn dict<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    deref(doc, o)?.as_dict().ok()
}

fn number(o: &Object) -> Option<f32> {
    match o {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(r) => Some(*r),
        _ => None,
    }
}

fn link(doc: &Document, annot: &Dictionary) -> Option<Link> {
    if annot.get(b"Subtype").ok()?.as_name().ok()? != b"Link" {
        return None;
    }
    let action = dict(doc, annot.get(b"A").ok()?)?;
    if action.get(b"S").ok()?.as_name().ok()? != b"URI" {
        return None;
    }
    let uri = match deref(doc, action.get(b"URI").ok()?)? {
        Object::String(s, _) => String::from_utf8_lossy(s).trim().to_string(),
        _ => return None,
    };
    let rect: Vec<f32> = deref(doc, annot.get(b"Rect").ok()?)?.as_array().ok()?.iter().filter_map(|o| deref(doc, o).and_then(number)).collect();
    let [a, b, c, d] = rect[..] else { return None };
    (!uri.is_empty()).then_some(([a.min(c), b.min(d), a.max(c), b.max(d)], uri))
}

/// Los vínculos de cada página, en el orden de las páginas.
pub fn uri_links(doc: &Document) -> Vec<Vec<Link>> {
    doc.get_pages()
        .into_values()
        .map(|id| {
            let Ok(page) = doc.get_dictionary(id) else { return vec![] };
            let Some(annots) = page.get(b"Annots").ok().and_then(|a| deref(doc, a)).and_then(|a| a.as_array().ok()) else { return vec![] };
            annots.iter().filter_map(|a| dict(doc, a)).filter_map(|a| link(doc, a)).collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_annotations_become_links() {
        let pdf = crate::pdf::fixtures::pdf_with_link("https://www.cnv.gov.ar");
        let doc = Document::load_mem(&pdf).unwrap();
        assert_eq!(uri_links(&doc), vec![vec![([10.0, 90.0, 110.0, 110.0], "https://www.cnv.gov.ar".to_string())]]);
    }
}

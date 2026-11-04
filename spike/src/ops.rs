// Cuenta operadores de texto directamente en el content stream, para comparar
// contra los objetos de texto de pdfium y ver si hace falta un segundo parser.

use lopdf::{Document, content::Content};

pub fn text_show_ops(path: &str, page_no: u32) -> usize {
    let doc = Document::load(path).expect("lopdf no pudo abrir el PDF");
    let page_id = *doc.get_pages().get(&page_no).expect("página inexistente");
    let data = doc.get_page_content(page_id);
    let content = Content::decode(&data).unwrap_or(Content { operations: vec![] });
    content.operations.iter().filter(|op| matches!(op.operator.as_str(), "Tj" | "TJ" | "'" | "\"")).count()
}

/// Cuenta los tipos de elemento (/S) del árbol de estructura lógica (Tagged PDF).
pub fn struct_types(path: &str) -> std::collections::BTreeMap<String, usize> {
    use lopdf::Object;
    let doc = Document::load(path).expect("lopdf no pudo abrir el PDF");
    let mut counts = std::collections::BTreeMap::new();
    let Ok(root) = doc.catalog().and_then(|c| c.get(b"StructTreeRoot")).cloned() else { return counts };
    let mut stack = vec![root];
    let mut seen = std::collections::HashSet::new();
    while let Some(obj) = stack.pop() {
        let obj = match obj {
            Object::Reference(id) => {
                if !seen.insert(id) {
                    continue;
                }
                match doc.get_object(id) {
                    Ok(o) => o.clone(),
                    Err(_) => continue,
                }
            }
            o => o,
        };
        match obj {
            Object::Array(a) => stack.extend(a),
            Object::Dictionary(d) => {
                if let Ok(Object::Name(s)) = d.get(b"S") {
                    *counts.entry(String::from_utf8_lossy(s).into_owned()).or_insert(0) += 1;
                }
                if let Ok(k) = d.get(b"K") {
                    stack.push(k.clone());
                }
            }
            _ => {}
        }
    }
    counts
}

/// Para cada `Table` del árbol de estructura: página (por /Pg del primer descendiente que la
/// tenga), filas `TR` y celdas por fila.
pub fn tagged_tables(path: &str) -> Vec<(Option<u32>, Vec<usize>)> {
    use lopdf::{Dictionary, Object, ObjectId};
    let doc = Document::load(path).expect("lopdf no pudo abrir el PDF");
    let page_no: std::collections::HashMap<ObjectId, u32> = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let deref = |o: &Object| -> Option<Dictionary> {
        match o {
            Object::Reference(id) => doc.get_dictionary(*id).ok().cloned(),
            Object::Dictionary(d) => Some(d.clone()),
            _ => None,
        }
    };
    let kids = |d: &Dictionary| -> Vec<Dictionary> {
        match d.get(b"K") {
            Ok(Object::Array(a)) => a.iter().filter_map(deref).collect(),
            Ok(o) => deref(o).into_iter().collect(),
            Err(_) => vec![],
        }
    };
    let s_of = |d: &Dictionary| d.get(b"S").ok().and_then(|o| o.as_name().ok()).map(|n| String::from_utf8_lossy(n).into_owned());
    fn find_pg(d: &Dictionary, kids: &dyn Fn(&Dictionary) -> Vec<Dictionary>, pages: &std::collections::HashMap<ObjectId, u32>) -> Option<u32> {
        if let Ok(Object::Reference(id)) = d.get(b"Pg") {
            return pages.get(id).copied();
        }
        kids(d).iter().find_map(|k| find_pg(k, kids, pages))
    }
    let mut out = Vec::new();
    let Some(root) = doc.catalog().ok().and_then(|c| c.get(b"StructTreeRoot").ok()).and_then(deref) else { return out };
    let mut stack = vec![root];
    while let Some(d) = stack.pop() {
        if s_of(&d).as_deref() == Some("Table") {
            // Las filas pueden estar directas o dentro de THead/TBody/TFoot.
            let mut rows = Vec::new();
            let mut q = kids(&d);
            while let Some(k) = q.pop() {
                match s_of(&k).as_deref() {
                    Some("TR") => rows.push(kids(&k).iter().filter(|c| matches!(s_of(c).as_deref(), Some("TD" | "TH"))).count()),
                    Some("THead" | "TBody" | "TFoot") => q.extend(kids(&k).into_iter().rev()),
                    _ => {}
                }
            }
            out.push((find_pg(&d, &kids, &page_no), rows));
        } else {
            stack.extend(kids(&d));
        }
    }
    out.sort_by_key(|t| t.0);
    out
}

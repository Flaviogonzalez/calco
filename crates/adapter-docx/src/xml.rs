//! Un árbol mínimo del XML de una parte del paquete. Las partes de un docx son chicas (unos
//! MB a lo sumo) y recorrerlas como árbol es más claro que con eventos.
//!
//! Los nombres quedan sin prefijo (`w:p` → `p`): el prefijo es una convención del archivo,
//! no parte del nombre.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

#[derive(Debug, Clone, Default)]
pub struct El {
    pub name: String,
    attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone)]
pub enum Node {
    El(El),
    Text(String),
}

impl El {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Los elementos hijos, en orden.
    pub fn els(&self) -> impl Iterator<Item = &El> {
        self.children.iter().filter_map(|n| match n {
            Node::El(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&El> {
        self.els().find(|e| e.name == name)
    }

    /// El texto directo, sin el de los hijos.
    pub fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|n| match n {
                Node::Text(t) => Some(t.as_str()),
                Node::El(_) => None,
            })
            .collect()
    }

    /// Los descendientes con ese nombre, en orden de documento, sin entrar en ellos.
    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a El>) {
        for e in self.els() {
            if e.name == name {
                out.push(e);
            } else {
                e.find_all(name, out);
            }
        }
    }
}

fn element(e: &BytesStart) -> Result<El, String> {
    let mut attrs = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(|e| e.to_string())?;
        let key = String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned();
        let value = a.unescape_value().map_err(|e| e.to_string())?.into_owned();
        attrs.push((key, value));
    }
    Ok(El { name: String::from_utf8_lossy(e.local_name().as_ref()).into_owned(), attrs, children: Vec::new() })
}

/// El elemento raíz.
pub fn parse(xml: &str) -> Result<El, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut stack = vec![El::default()];
    loop {
        match reader.read_event().map_err(|e| format!("xml en {}: {e}", reader.buffer_position()))? {
            Event::Start(e) => stack.push(element(&e)?),
            Event::Empty(e) => {
                let el = element(&e)?;
                stack.last_mut().unwrap().children.push(Node::El(el));
            }
            Event::End(_) => {
                let el = stack.pop().ok_or("cierre sin apertura")?;
                stack.last_mut().ok_or("cierre sin apertura")?.children.push(Node::El(el));
            }
            Event::Text(t) => {
                let text = t.unescape().map_err(|e| e.to_string())?.into_owned();
                stack.last_mut().unwrap().children.push(Node::Text(text));
            }
            Event::CData(t) => {
                let text = String::from_utf8_lossy(&t).into_owned();
                stack.last_mut().unwrap().children.push(Node::Text(text));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let root = stack.pop().filter(|_| stack.is_empty()).ok_or("elementos sin cerrar")?;
    root.els().next().cloned().ok_or_else(|| "sin elemento raíz".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_their_prefix_and_text_keeps_its_spaces() {
        let r = parse(r#"<w:document xmlns:w="x"><w:body><w:p><w:r><w:t xml:space="preserve"> Hola &amp; chau </w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#).unwrap();
        assert_eq!(r.name, "document");
        let body = r.child("body").unwrap();
        assert_eq!(body.els().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["p", "sectPr"]);
        let mut ts = Vec::new();
        r.find_all("t", &mut ts);
        assert_eq!(ts[0].text(), " Hola & chau ");
        assert_eq!(ts[0].attr("space"), Some("preserve"));
    }
}

//! Cadena de herramientas: historial XMP, CreatorTool, Creator y Producer, de la más
//! vieja a la más nueva y sin repetidos. Es solo una etiqueta para agrupar en el
//! observatorio; ninguna etapa decide nada con ella.

use crate::find;

pub fn chain(bytes: &[u8], creator: Option<String>, producer: Option<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        let s = s.trim().to_string();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    for x in xmp_packets(bytes) {
        for v in values(x, "stEvt:softwareAgent") {
            push(v);
        }
        for v in values(x, "xmp:CreatorTool") {
            push(v);
        }
    }
    creator.into_iter().for_each(&mut push);
    for x in xmp_packets(bytes) {
        for v in values(x, "pdf:Producer") {
            push(v);
        }
    }
    producer.into_iter().for_each(&mut push);
    out
}

/// Paquetes XMP sin comprimir. Los que están dentro de streams comprimidos no se ven, y
/// para una etiqueta eso alcanza: Producer y Creator ya vienen de pdfium.
fn xmp_packets(bytes: &[u8]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = find(&bytes[from..], b"<x:xmpmeta") {
        let start = from + i;
        let Some(len) = find(&bytes[start..], b"</x:xmpmeta>") else { break };
        if let Ok(s) = std::str::from_utf8(&bytes[start..start + len]) {
            out.push(s);
        }
        from = start + len;
    }
    out
}

/// Valores de una propiedad XMP, como elemento (`<p>v</p>`) o como atributo (`p="v"`).
fn values(xml: &str, prop: &str) -> Vec<String> {
    let mut out = Vec::new();
    let open = format!("<{prop}>");
    let close = format!("</{prop}>");
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        rest = &rest[i + open.len()..];
        if let Some(j) = rest.find(&close) {
            out.push(unescape(&rest[..j]));
            rest = &rest[j..];
        }
    }
    let attr = format!("{prop}=\"");
    let mut rest = xml;
    while let Some(i) = rest.find(&attr) {
        rest = &rest[i + attr.len()..];
        if let Some(j) = rest.find('"') {
            out.push(unescape(&rest[..j]));
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_then_creator_then_producer_without_duplicates() {
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
            <rdf:li stEvt:action="converted" stEvt:softwareAgent="Microsoft Word"/>
            <xmp:CreatorTool>Microsoft&#174; Word</xmp:CreatorTool>
            <pdf:Producer>iLovePDF</pdf:Producer>
        </x:xmpmeta>"#;
        let pdf = format!("%PDF-1.7\n{xmp}\n");
        let c = chain(pdf.as_bytes(), Some("Microsoft Word".into()), Some("iText 7".into()));
        assert_eq!(c, vec!["Microsoft Word", "Microsoft&#174; Word", "iLovePDF", "iText 7"]);
    }

    #[test]
    fn without_xmp_uses_pdfium_metadata() {
        assert_eq!(chain(b"%PDF-1.4", None, Some("Ghostscript".into())), vec!["Ghostscript"]);
    }
}

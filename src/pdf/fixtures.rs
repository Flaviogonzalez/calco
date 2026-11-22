//! PDFs sintéticos para tests, con offsets de xref correctos.

use crate::pdf::revisions;

/// PDF mínimo de una página con offsets de xref correctos. `filler` va después del
/// encabezado (para simular la sección de primera página de un linealizado).
pub fn minimal_pdf(filler: &str) -> Vec<u8> {
    pdf(
        filler,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
        ],
    )
}

/// Dos páginas con marcadores: "Estados contables" lleva a la primera y adentro tiene
/// "Nota 1", que lleva a la segunda.
pub fn pdf_with_outlines() -> Vec<u8> {
    pdf(
        "",
        &[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
            "<< /Type /Outlines /First 6 0 R /Last 6 0 R /Count 2 >>",
            "<< /Title (Estados contables) /Parent 5 0 R /First 7 0 R /Last 7 0 R /Count 1 /Dest [3 0 R /Fit] >>",
            "<< /Title (Nota 1) /Parent 6 0 R /Dest [4 0 R /Fit] >>",
        ],
    )
}

/// Un `ToUnicode` roto: del `0x41` al `0x50` van a `a`…`p`, y del `0x61` al `0x70` también, así
/// que cada letra tiene dos códigos.
pub const COLLIDING_TO_UNICODE: &str = "/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CMapName /Broken-UCS def
/CMapType 2 def
1 begincodespacerange
<00> <FF>
endcodespacerange
2 beginbfrange
<41> <50> <0061>
<61> <70> <0061>
endbfrange
endcmap
CMapName currentdict /CMap defineresource pop
end
end";

/// Una página con una línea de 32 letras (`A`…`P` y `a`…`p`) en una fuente cuyo `ToUnicode`
/// es `cmap`.
pub fn pdf_with_to_unicode(cmap: &str) -> Vec<u8> {
    let content = "BT /F1 12 Tf 10 100 Td (ABCDEFGHIJKLMNOPabcdefghijklmnop) Tj ET";
    pdf(
        "",
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Broken /ToUnicode 6 0 R >>",
            &format!("<< /Length {} >>
stream
{content}
endstream", content.len()),
            &format!("<< /Length {} >>
stream
{cmap}
endstream", cmap.len()),
        ],
    )
}

/// Una página con una línea de texto y un vínculo encima, de (10, 90) a (110, 110).
pub fn pdf_with_link(uri: &str) -> Vec<u8> {
    let content = "BT /F1 12 Tf 12 95 Td (CNV) Tj ET";
    pdf(
        "",
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R /Annots [6 0 R] >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            &format!("<< /Length {} >>
stream
{content}
endstream", content.len()),
            &format!("<< /Type /Annot /Subtype /Link /Rect [10 90 110 110] /A << /S /URI /URI ({uri}) >> >>"),
        ],
    )
}

/// Los objetos `1 0 obj`, `2 0 obj`… en orden, con su xref; el 1 es el catálogo.
fn pdf(filler: &str, objs: &[&str]) -> Vec<u8> {
    let mut s = format!("%PDF-1.7\n{filler}");
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(s.len());
        s += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let xref = s.len();
    s += &format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1);
    for o in offs {
        s += &format!("{o:010} 00000 n\r\n");
    }
    s += &format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1);
    s.into_bytes()
}

/// Agrega una actualización incremental (un diccionario Info nuevo).
pub fn append_update(mut pdf: Vec<u8>) -> Vec<u8> {
    let prev = revisions(&pdf);
    let last = *prev.ends.last().unwrap();
    let prev_xref: usize = {
        let tail = String::from_utf8_lossy(&pdf[last.saturating_sub(40)..last]).into_owned();
        tail.split_whitespace().rev().nth(1).unwrap().parse().unwrap()
    };
    let obj = pdf.len();
    pdf.extend(b"4 0 obj\n<< /Producer (Firma) >>\nendobj\n");
    let xref = pdf.len();
    pdf.extend(
        format!(
            "xref\n0 1\n0000000000 65535 f\r\n4 1\n{obj:010} 00000 n\r\ntrailer\n<< /Size 5 /Root 1 0 R /Info 4 0 R /Prev {prev_xref} >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .bytes(),
    );
    pdf
}

/// Actualización incremental que agrega una segunda página.
pub fn append_page_update(mut pdf: Vec<u8>) -> Vec<u8> {
    let last = *revisions(&pdf).ends.last().unwrap();
    let tail = String::from_utf8_lossy(&pdf[last.saturating_sub(40)..last]).into_owned();
    let prev_xref: usize = tail.split_whitespace().rev().nth(1).unwrap().parse().unwrap();
    let pages = pdf.len();
    pdf.extend(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>\nendobj\n");
    let page = pdf.len();
    pdf.extend(b"5 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>\nendobj\n");
    let xref = pdf.len();
    pdf.extend(
        format!(
            "xref\n0 1\n0000000000 65535 f\r\n2 1\n{pages:010} 00000 n\r\n5 1\n{page:010} 00000 n\r\ntrailer\n<< /Size 6 /Root 1 0 R /Prev {prev_xref} >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .bytes(),
    );
    pdf
}

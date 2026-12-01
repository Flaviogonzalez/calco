use super::revisions;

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

pub fn pdf_with_to_unicode(cmap: &str) -> Vec<u8> {
    let content = "BT /F1 12 Tf 10 100 Td (ABCDEFGHIJKLMNOPabcdefghijklmnop) Tj ET";
    pdf(
        "",
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Broken /ToUnicode 6 0 R >>",
            &format!(
                "<< /Length {} >>
stream
{content}
endstream",
                content.len()
            ),
            &format!(
                "<< /Length {} >>
stream
{cmap}
endstream",
                cmap.len()
            ),
        ],
    )
}

pub fn pdf_with_link(uri: &str) -> Vec<u8> {
    let content = "BT /F1 12 Tf 12 95 Td (ABC) Tj ET";
    pdf(
        "",
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R /Annots [6 0 R] >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            &format!(
                "<< /Length {} >>
stream
{content}
endstream",
                content.len()
            ),
            &format!("<< /Type /Annot /Subtype /Link /Rect [10 90 110 110] /A << /S /URI /URI ({uri}) >> >>"),
        ],
    )
}

pub const PRIVATE_USE_TO_UNICODE: &str = "/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CMapName /PrivateUse-UCS def
/CMapType 2 def
1 begincodespacerange
<00> <FF>
endcodespacerange
2 beginbfrange
<41> <50> <E000>
<61> <70> <E010>
endbfrange
endcmap
CMapName currentdict /CMap defineresource pop
end
end";

pub fn page_pdf(page: &str, content: &str, extra: &[&str]) -> Vec<u8> {
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] {page} /Resources << /Font << /F1 4 0 R >> /XObject << /Im1 6 0 R >> >> /Contents 5 0 R >>"
    );
    let stream = format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len());
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        &page,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        &stream,
    ];
    objs.extend_from_slice(extra);
    pdf("", &objs)
}

pub fn text_pdf(rotate: u32) -> Vec<u8> {
    page_pdf(&format!("/Rotate {rotate}"), "BT /F1 12 Tf 20 160 Td (Hello world) Tj 0 -20 Td (second line) Tj ET", &[])
}

pub fn scan_pdf() -> Vec<u8> {
    let image = "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\nstream\nx\nendstream";
    page_pdf("", "q 200 0 0 200 0 0 cm /Im1 Do Q", &[image])
}

pub fn curves_pdf() -> Vec<u8> {
    let content: Vec<String> = (0..50).map(|i| format!("10 {y} m 190 {y} l S", y = 10 + i * 3)).collect();
    page_pdf("", &content.join("\n"), &[])
}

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

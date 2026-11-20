use adapter_docx::DocxAdapter;
use broker::{Adapted, Adapter, Ctx};
use ir::{Align, Block, BlobStored, Cell, Delimiter, Document, FurnitureOn, NotePlace, Numbering, Region, Row, Script, StyleOrigin, VAlign, Value};
use std::io::Write;
use store::{Lineage, Store};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

fn styles() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles {W}>
  <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi"/><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:jc w:val="both"/><w:spacing w:after="120"/></w:pPr></w:style>
  <w:style w:type="paragraph" w:styleId="Puesto"><w:name w:val="Title"/><w:rPr><w:sz w:val="56"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Subttulo"><w:name w:val="Subtitle"/></w:style>
  <w:style w:type="paragraph" w:styleId="Ttulo1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:jc w:val="left"/></w:pPr><w:rPr><w:rFonts w:ascii="Arial"/><w:b/><w:color w:val="2F5496"/><w:sz w:val="32"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Ttulo2"><w:name w:val="heading 2"/><w:basedOn w:val="Ttulo1"/><w:rPr><w:sz w:val="26"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Ttulo8"><w:name w:val="heading 8"/></w:style>
  <w:style w:type="paragraph" w:styleId="Descripcin"><w:name w:val="caption"/><w:rPr><w:i/></w:rPr></w:style>
  <w:style w:type="character" w:styleId="Refdenotaalpie"><w:name w:val="footnote reference"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style>
  <w:style w:type="table" w:styleId="Tablaconcuadrcula"><w:name w:val="Table Grid"/></w:style>
</w:styles>"#
    )
}

const THEME: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Calibri Light"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;

const NUMBERING: &str = r#"<w:numbering xmlns:w="x"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1)"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl></w:abstractNum><w:num w:numId="5"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#;

const FOOTNOTES: &str = r#"<w:footnotes xmlns:w="x"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:rPr><w:rStyle w:val="Refdenotaalpie"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> Reexpresada en moneda homogénea.</w:t></w:r></w:p></w:footnote></w:footnotes>"#;

const RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="hyperlink" Target="https://www.cnv.gov.ar" TargetMode="External"/><Relationship Id="rId2" Type="image" Target="media/image1.png"/><Relationship Id="rId3" Type="header" Target="header1.xml"/></Relationships>"#;

const CORE: &str = r#"<cp:coreProperties xmlns:cp="c" xmlns:dc="d" xmlns:dcterms="t"><dc:title>Balance 2026</dc:title><dc:creator>Contaduría; Auditoría</dc:creator><cp:keywords>balance, cnv</cp:keywords><dcterms:created>2026-08-31T10:00:00Z</dcterms:created></cp:coreProperties>"#;

fn p(style: Option<&str>, runs: &str) -> String {
    let ppr = style.map(|s| format!(r#"<w:pPr><w:pStyle w:val="{s}"/></w:pPr>"#)).unwrap_or_default();
    format!("<w:p>{ppr}{runs}</w:p>")
}

fn r(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn item(level: u8, text: &str) -> String {
    format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="5"/></w:numPr></w:pPr>{}</w:p>"#, r(text))
}

fn tc(props: &str, text: &str) -> String {
    format!("<w:tc><w:tcPr>{props}</w:tcPr>{}</w:tc>", p(None, &r(text)))
}

fn document() -> String {
    let header = format!(r#"<w:tr><w:trPr><w:tblHeader/></w:trPr>{}{}</w:tr>"#, tc("", ""), tc(r#"<w:gridSpan w:val="2"/><w:vAlign w:val="bottom"/>"#, "Ejercicio"));
    let first = format!("<w:tr>{}{}{}</w:tr>", tc(r#"<w:vMerge w:val="restart"/>"#, "Caja"), tc(r#"<w:shd w:val="clear" w:fill="d9d9d9"/>"#, "$ 1.234"), tc("", "12,5%"));
    let second = format!("<w:tr>{}{}{}</w:tr>", tc("<w:vMerge/>", ""), tc("", "(582.217.367)"), tc("", "30/06/2026"));
    let footnote = r#"<w:r><w:rPr><w:rStyle w:val="Refdenotaalpie"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#;
    let body = [
        p(Some("Puesto"), &r("Estados contables")),
        p(Some("Subttulo"), &r("al 30 de junio de 2026")),
        p(Some("Ttulo1"), &r("Nota 1 – Criterios")),
        p(None, &(r("Los importes están ") + r#"<w:r><w:rPr><w:b/></w:rPr><w:t>en pesos</w:t></w:r>"# + footnote + &r("."))),
        // En negrita pero sin estilo de título: Word no lo declara, es un párrafo.
        p(None, r#"<w:r><w:rPr><w:b/></w:rPr><w:t>Aclaración</w:t></w:r>"#),
        p(Some("Ttulo2"), r#"<w:hyperlink r:id="rId1"><w:r><w:t>1.1 Caja</w:t></w:r></w:hyperlink><w:del><w:r><w:delText>borrado</w:delText></w:r></w:del>"#),
        item(0, "Caja y bancos"),
        item(1, "En pesos"),
        item(0, "Inversiones"),
        p(Some("Descripcin"), &r("Cuadro 1: disponibilidades")),
        format!(r#"<w:tbl><w:tblPr><w:tblStyle w:val="Tablaconcuadrcula"/><w:tblLook w:firstRow="1" w:firstColumn="1"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{header}{first}{second}</w:tbl>"#),
        p(None, r#"<w:r><w:drawing><a:graphic><a:graphicData><a:blip r:embed="rId2"/></a:graphicData></a:graphic></w:drawing></w:r>"#),
        r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single"/></w:pBdr></w:pPr></w:p>"#.to_string(),
        p(None, ""),
        p(Some("Ttulo8"), &r("Detalle")),
        // Otra vez el estilo de título, fuera del tramo inicial: es un párrafo.
        p(Some("Puesto"), &r("Anexo")),
    ]
    .concat();
    let sect = r#"<w:sectPr><w:headerReference w:type="default" r:id="rId3"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1134" w:bottom="1440" w:left="1701"/><w:cols w:num="1"/></w:sectPr>"#;
    format!(r#"<?xml version="1.0" encoding="UTF-8"?><w:document {W}><w:body>{body}{sect}</w:body></w:document>"#)
}

fn header() -> String {
    format!(r#"<w:hdr {W}>{}</w:hdr>"#, p(None, &r("PGA VALORES S.A.")))
}

fn docx(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        for (name, body) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

fn full() -> Vec<u8> {
    let (doc, styles, header) = (document(), styles(), header());
    docx(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", doc.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/theme/theme1.xml", THEME.as_bytes()),
        ("word/numbering.xml", NUMBERING.as_bytes()),
        ("word/footnotes.xml", FOOTNOTES.as_bytes()),
        ("word/header1.xml", header.as_bytes()),
        ("word/_rels/document.xml.rels", RELS.as_bytes()),
        ("word/media/image1.png", b"\x89PNG imagen"),
        ("docProps/core.xml", CORE.as_bytes()),
    ])
}

fn adapt(name: &str, bytes: &[u8]) -> (Store, Document) {
    let dir = std::env::temp_dir().join(format!("il-docx-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = Store::open(dir).unwrap();
    let blob = s.put(bytes, |h| Lineage { entity: h, generated_by: "test".into(), derived_from: vec![], provenance: None }).unwrap();
    let input = BlobStored { blob, size: bytes.len() as u64, declared_type: Some("pdf".into()), provenance: "test".into(), meta: Default::default(), parent: None };
    let a = DocxAdapter::new();
    assert!(a.claims(bytes));
    let out = a.adapt(&input, bytes, &Ctx::new(1, &s));
    let [Ok(Adapted::Front { document, declared })] = &out[..] else { panic!("{out:?}") };
    // Como sale del engine: terminado por el host con lo que declaró.
    let doc = front::Front::new().finish(*document.clone(), front::Declared::Roles(declared));
    assert_eq!((doc.origin, doc.back), (blob, None), "un docx no tiene backend");
    assert_eq!(doc.check(), Vec::<String>::new());
    (s, doc)
}

/// Una llamada en el encabezado a una nota que no está, y una llamada adentro de una nota:
/// ninguna llama a nada, así que el documento sigue cumpliendo el contrato (`adapt` lo verifica).
#[test]
fn note_calls_outside_the_body_do_not_dangle() {
    let call = |id: &str| format!(r#"<w:r><w:rPr><w:rStyle w:val="Refdenotaalpie"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#);
    let header = format!(r#"<w:hdr {W}>{}</w:hdr>"#, p(None, &(r("PGA VALORES S.A.") + &call("9"))));
    let footnotes = FOOTNOTES.replace(" Reexpresada en moneda homogénea.</w:t></w:r>", &format!(" Reexpresada en moneda homogénea.</w:t></w:r>{}", call("1")));
    let (doc, styles) = (document(), styles());
    let bytes = docx(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", doc.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/footnotes.xml", footnotes.as_bytes()),
        ("word/header1.xml", header.as_bytes()),
        ("word/_rels/document.xml.rels", RELS.as_bytes()),
    ]);
    let (_, d) = adapt("dangling-notes", &bytes);
    let mut calls = Vec::new();
    let mut d = d;
    d.each_text_mut(&mut |t| calls.extend(t.runs.iter().filter_map(|r| r.note.clone())));
    assert_eq!(calls, ["n1"], "solo queda la llamada del cuerpo");
}

fn at(row: &Row, col: u32) -> Option<&Cell> {
    row.cells.iter().find(|c| c.col == col)
}

#[test]
fn styles_become_the_hierarchy_and_the_cover_goes_to_meta() {
    let (_, doc) = adapt("full", &full());
    let kinds: Vec<String> = doc
        .blocks
        .iter()
        .map(|b| match b {
            Block::Heading(h) => format!("h{} {}", h.level, h.body.text),
            Block::Paragraph(t) => format!("¶ {}", t.text),
            Block::List(l) => format!("lista {}", l.items.len()),
            Block::Table(_) => "tabla".into(),
            Block::Figure(_) => "figura".into(),
            Block::Rule { .. } => "raya".into(),
            Block::Gap { .. } => "hueco".into(),
        })
        .collect();
    assert_eq!(
        kinds,
        ["h1 Nota 1 – Criterios", "¶ Los importes están en pesos1.", "¶ Aclaración", "h2 1.1 Caja", "lista 2", "tabla", "figura", "raya", "h6 Detalle", "¶ Anexo"],
        "Word tiene nueve niveles; el 8 queda en 6"
    );
    assert_eq!(doc.meta.title.as_ref().unwrap().text, "Estados contables");
    assert_eq!(doc.meta.subtitle.as_ref().unwrap().text, "al 30 de junio de 2026");
    assert_eq!((doc.meta.authors.len(), doc.meta.keywords.len(), doc.meta.date.as_deref()), (2, 2, Some("2026-08-31")));

    // La procedencia es el elemento del cuerpo: el párrafo vacío cuenta, aunque no salga.
    let Block::Heading(h1) = &doc.blocks[0] else { panic!() };
    assert_eq!(h1.body.source.regions, [Region::Element { index: 2 }]);
    let Block::Heading(last) = &doc.blocks[8] else { panic!() };
    assert_eq!(last.body.source.regions, [Region::Element { index: 14 }]);
}

#[test]
fn runs_carry_the_resolved_format_links_and_note_calls() {
    let (_, doc) = adapt("runs", &full());
    let Block::Heading(h1) = &doc.blocks[0] else { panic!() };
    let f = &h1.body.runs[0].format;
    assert_eq!((f.font.as_str(), f.size, f.bold, f.color.as_str()), ("Arial", 16.0, true, "#2F5496"));
    assert_eq!((h1.body.style.as_str(), h1.body.format.align), ("Ttulo1", Align::Left));

    let Block::Paragraph(p) = &doc.blocks[1] else { panic!() };
    assert_eq!(p.format.align, Align::Justify, "del estilo Normal");
    assert_eq!(p.format.space_after, 6.0);
    let lens: Vec<(u32, bool, Script)> = p.runs.iter().map(|r| (r.len, r.format.bold, r.format.script)).collect();
    assert_eq!(lens, [(19, false, Script::Normal), (8, true, Script::Normal), (1, false, Script::Super), (1, false, Script::Normal)]);
    assert_eq!(p.runs[0].format.font, "Calibri", "la fuente del tema");
    assert_eq!(p.runs[2].note.as_deref(), Some("n1"));
    assert_eq!(doc.notes.len(), 1);
    assert_eq!((doc.notes[0].place, doc.notes[0].blocks[0].plain_text()), (NotePlace::Foot, "Reexpresada en moneda homogénea.".into()));

    let Block::Heading(h2) = &doc.blocks[3] else { panic!() };
    assert_eq!(h2.body.runs[0].link.as_deref(), Some("https://www.cnv.gov.ar"));
    assert_eq!(h2.body.text, "1.1 Caja", "lo borrado con control de cambios no cuenta");

    // La hoja del contrato es la del documento.
    assert!(doc.styles.iter().all(|s| s.origin == StyleOrigin::Declared));
    assert!(doc.styles.iter().any(|s| s.id == "Refdenotaalpie" && s.kind == ir::StyleKind::Character));
}

#[test]
fn lists_tables_figures_and_sections() {
    let (s, doc) = adapt("blocks", &full());
    let Block::List(l) = &doc.blocks[4] else { panic!() };
    assert_eq!((l.numbering, l.delimiter, l.start, l.ordered), (Numbering::LowerAlpha, Delimiter::Paren, 1, true));
    let [Block::Paragraph(first), Block::List(nested)] = &l.items[0][..] else { panic!("{:#?}", l.items[0]) };
    assert_eq!((first.text.as_str(), nested.numbering), ("Caja y bancos", Numbering::Bullet));

    let Block::Table(t) = &doc.blocks[5] else { panic!() };
    assert_eq!((t.columns.len(), t.head.len(), t.rows.len(), t.label_columns, t.style.as_str()), (3, 1, 2, 1, "Tablaconcuadrcula"));
    assert_eq!(t.columns.iter().map(|c| c.width).collect::<Vec<_>>(), [0.5, 0.25, 0.25]);
    assert_eq!(t.caption[0].plain_text(), "Cuadro 1: disponibilidades", "la leyenda de antes es de la tabla");
    let spanning = at(&t.head[0], 1).unwrap();
    assert_eq!((spanning.text.as_str(), spanning.col_span, spanning.valign), ("Ejercicio", 2, VAlign::Bottom));
    let caja = at(&t.rows[0], 0).unwrap();
    assert_eq!((caja.text.as_str(), caja.row_span), ("Caja", 2), "vMerge: la celda abarca dos filas");
    assert!(at(&t.rows[1], 0).is_none());
    assert_eq!(at(&t.rows[0], 1).unwrap().fill.as_deref(), Some("#D9D9D9"));
    let value = |r: usize, c: u32| at(&t.rows[r], c).and_then(|c| c.value.clone());
    assert_eq!(value(0, 1), Some(Value::Money { num: "1234".into(), currency: "$".into() }));
    assert_eq!(value(1, 1), Some(Value::Num("-582217367".into())));
    assert_eq!(value(1, 2), Some(Value::Date("2026-06-30".into())));

    let Block::Figure(f) = &doc.blocks[6] else { panic!() };
    assert_eq!(s.get(&f.image.unwrap()).unwrap(), b"\x89PNG imagen");

    let [sec] = &doc.sections[..] else { panic!("{:?}", doc.sections) };
    assert_eq!((sec.from, sec.page.width, sec.margins.left, sec.columns), (0, 595.3, 85.05, 1));
    assert_eq!((sec.headers[0].on, sec.headers[0].blocks[0].plain_text()), (FurnitureOn::All, "PGA VALORES S.A.".into()));
}

#[test]
fn without_styles_everything_is_a_paragraph() {
    let doc = document();
    let bytes = docx(&[("word/document.xml", doc.as_bytes())]);
    let (_, doc) = adapt("bare", &bytes);
    assert!(!doc.blocks.iter().any(|b| matches!(b, Block::Heading(_))));
    assert!(doc.meta.title.is_none());
    assert_eq!(doc.styles.len(), 1, "solo el Normal de Word");
}

#[test]
fn only_word_packages_are_claimed() {
    let a = DocxAdapter::new();
    assert!(!a.claims(&docx(&[("xl/workbook.xml", b"<workbook/>")])), "un xlsx no es un docx");
    assert!(!a.claims(b"%PDF-1.7"));
}

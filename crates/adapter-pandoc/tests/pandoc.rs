use adapter_pandoc::PandocAdapter;
use broker::{Adapted, Adapter, Ctx};
use ir::{Align, Block, BlobStored, Caps, Delimiter, Document, Numbering, Script, Value};
use serde_json::json;
use store::{Lineage, Store};

fn s(t: &str) -> serde_json::Value {
    json!({"t": "Str", "c": t})
}

fn sp() -> serde_json::Value {
    json!({"t": "Space"})
}

fn plain(xs: Vec<serde_json::Value>) -> serde_json::Value {
    json!({"t": "Plain", "c": xs})
}

const ATTR: [&str; 0] = [];

fn attr() -> serde_json::Value {
    json!(["", ATTR, ATTR])
}

fn cell(text: &str, align: &str, rows: u32, cols: u32) -> serde_json::Value {
    json!([attr(), {"t": align}, rows, cols, [plain(vec![s(text)])]])
}

/// Un documento con cada constructor del AST de `pandoc-types` 1.23.
fn ast() -> serde_json::Value {
    let table = json!({"t": "Table", "c": [
        attr(),
        [null, [plain(vec![s("Cuadro"), sp(), s("1")])]],
        [[{"t": "AlignLeft"}, {"t": "ColWidth", "c": 0.5}], [{"t": "AlignRight"}, {"t": "ColWidthDefault"}], [{"t": "AlignRight"}, {"t": "ColWidthDefault"}]],
        [attr(), [[attr(), [cell("", "AlignDefault", 1, 1), cell("Ejercicio", "AlignCenter", 1, 2)]]]],
        [[attr(), 1, [], [
            [attr(), [cell("Caja", "AlignDefault", 2, 1), cell("$ 1.234", "AlignDefault", 1, 1), cell("12,5%", "AlignDefault", 1, 1)]],
            [attr(), [cell("(582.217.367)", "AlignDefault", 1, 1), cell("30/06/2026", "AlignDefault", 1, 1)]]
        ]]],
        [attr(), [[attr(), [cell("Total", "AlignDefault", 1, 1), cell("1.234", "AlignDefault", 1, 1), cell("", "AlignDefault", 1, 1)]]]]
    ]});
    json!({
        "pandoc-api-version": [1, 23, 1],
        "meta": {
            "title": {"t": "MetaInlines", "c": [s("Estados"), sp(), s("contables")]},
            "author": {"t": "MetaList", "c": [{"t": "MetaInlines", "c": [s("Contaduría")]}, {"t": "MetaString", "c": "Auditoría"}]},
            "date": {"t": "MetaString", "c": "2026-08-31"},
            "keywords": {"t": "MetaList", "c": [{"t": "MetaString", "c": "balance"}]}
        },
        "blocks": [
            {"t": "Header", "c": [1, attr(), [s("Nota"), sp(), s("1")]]},
            {"t": "Para", "c": [
                s("Las"), sp(), {"t": "Emph", "c": [s("cifras")]}, sp(), {"t": "Strong", "c": [s("están")]}, sp(),
                {"t": "Underline", "c": [s("en")]}, sp(), {"t": "Strikeout", "c": [s("miles")]}, sp(), {"t": "SmallCaps", "c": [s("pesos")]},
                {"t": "Superscript", "c": [s("a")]}, {"t": "Subscript", "c": [s("b")]},
                {"t": "Note", "c": [{"t": "Para", "c": [s("Moneda"), sp(), s("homogénea.")]}]},
                {"t": "SoftBreak"}, {"t": "Link", "c": [attr(), [s("CNV")], ["https://www.cnv.gov.ar", ""]]},
                {"t": "LineBreak"}, {"t": "Quoted", "c": [{"t": "DoubleQuote"}, [s("citado")]]}, sp(),
                {"t": "Code", "c": [attr(), "x=1"]}, sp(), {"t": "Math", "c": [{"t": "InlineMath"}, "a^2"]}, sp(),
                {"t": "Span", "c": [attr(), [s("tramo")]]}, sp(), {"t": "Cite", "c": [[], [s("[Pérez]")]]},
                {"t": "RawInline", "c": ["html", "<b>"]}, sp(), {"t": "Image", "c": [attr(), [s("logo")], ["logo.png", ""]]}
            ]},
            {"t": "OrderedList", "c": [[3, {"t": "LowerAlpha"}, {"t": "OneParen"}], [[plain(vec![s("uno")])], [plain(vec![s("dos")]), {"t": "BulletList", "c": [[plain(vec![s("adentro")])]]}]]]},
            {"t": "BulletList", "c": [[plain(vec![s("viñeta")])]]},
            table,
            {"t": "Figure", "c": [attr(), [null, [plain(vec![s("Gráfico")])]], [plain(vec![json!({"t": "Image", "c": [attr(), [], ["g.png", ""]]})])]]},
            {"t": "HorizontalRule"},
            {"t": "BlockQuote", "c": [{"t": "Para", "c": [s("cita")]}]},
            {"t": "Div", "c": [attr(), [{"t": "Para", "c": [s("división")]}]]},
            {"t": "LineBlock", "c": [[s("línea"), sp(), s("1")], [s("línea"), sp(), s("2")]]},
            {"t": "CodeBlock", "c": [attr(), "let x = 1;"]},
            {"t": "RawBlock", "c": ["html", "<hr/>"]},
            {"t": "DefinitionList", "c": [[[s("Término")], [[{"t": "Para", "c": [s("Definición")]}]]]]},
            {"t": "Header", "c": [9, attr(), [s("Hondo")]]}
        ]
    })
}

fn adapt(name: &str, bytes: &[u8]) -> Document {
    let dir = std::env::temp_dir().join(format!("il-pandoc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let st = Store::open(dir).unwrap();
    let blob = st.put(bytes, |h| Lineage { entity: h, generated_by: "test".into(), derived_from: vec![], provenance: None }).unwrap();
    let input = BlobStored { blob, size: bytes.len() as u64, declared_type: None, provenance: "test".into(), meta: Default::default(), parent: None };
    let a = PandocAdapter::without_binary();
    assert!(a.claims(bytes));
    let out = a.adapt(&input, bytes, &Ctx::new(1, &st));
    let [Ok(Adapted::Front { document, declared })] = &out[..] else { panic!("{out:?}") };
    let doc = front::Front::new().finish(*document.clone(), front::Declared::Roles(declared));
    assert_eq!(doc.check(), Vec::<String>::new());
    doc
}

#[test]
fn every_constructor_has_its_place() {
    let doc = adapt("all", ast().to_string().as_bytes());
    assert_eq!(doc.meta.title.as_ref().unwrap().text, "Estados contables");
    assert_eq!((doc.meta.authors.clone(), doc.meta.date.as_deref(), doc.meta.keywords.len()), (vec!["Contaduría".to_string(), "Auditoría".into()], Some("2026-08-31"), 1));
    let kinds: Vec<String> = doc
        .blocks
        .iter()
        .map(|b| match b {
            Block::Heading(h) => format!("h{} {}", h.level, h.body.text),
            Block::Paragraph(t) => format!("¶ {}", t.text),
            Block::List(l) => format!("lista {:?}", l.numbering),
            Block::Table(_) => "tabla".into(),
            Block::Figure(f) => format!("figura {}", ir::plain(&f.caption)),
            Block::Rule { .. } => "raya".into(),
            Block::Gap { .. } => "hueco".into(),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "h1 Nota 1",
            "¶ Las cifras están en miles pesosab1 CNV\n“citado” x=1 a^2 tramo [Pérez] logo",
            "lista LowerAlpha",
            "lista Bullet",
            "tabla",
            "figura Gráfico",
            "raya",
            "¶ cita",
            "¶ división",
            "¶ línea 1\nlínea 2",
            "¶ let x = 1;",
            "¶ Término",
            "¶ Definición",
            "h6 Hondo",
        ]
    );
}

#[test]
fn inline_formatting_becomes_runs() {
    let doc = adapt("runs", ast().to_string().as_bytes());
    let Block::Paragraph(p) = &doc.blocks[1] else { panic!() };
    let chars: Vec<char> = p.text.chars().collect();
    let mut at = 0;
    let mut by_text = Vec::new();
    for r in &p.runs {
        by_text.push((chars[at..at + r.len as usize].iter().collect::<String>(), r.clone()));
        at += r.len as usize;
    }
    let find = |t: &str| by_text.iter().find(|(s, _)| s == t).map(|(_, r)| r.clone()).unwrap_or_else(|| panic!("sin tramo {t:?}: {:?}", by_text.iter().map(|x| &x.0).collect::<Vec<_>>()));
    assert!(find("cifras").format.italic);
    assert!(find("están").format.bold);
    assert!(find("en").format.underline);
    assert!(find("miles").format.strike);
    assert_eq!(find("pesos").format.caps, Caps::Small);
    assert_eq!(find("a").format.script, Script::Super);
    assert_eq!(find("b").format.script, Script::Sub);
    assert_eq!(find("1").note.as_deref(), Some("n1"));
    assert_eq!(find("CNV").link.as_deref(), Some("https://www.cnv.gov.ar"));
    assert_eq!(find("x=1").format.font, "Courier New");
    assert_eq!(doc.notes[0].blocks[0].plain_text(), "Moneda homogénea.");
}

#[test]
fn lists_and_tables_keep_their_shape() {
    let doc = adapt("shape", ast().to_string().as_bytes());
    let Block::List(l) = &doc.blocks[2] else { panic!() };
    assert_eq!((l.start, l.delimiter, l.ordered), (3, Delimiter::Paren, true));
    assert!(matches!(&l.items[1][1], Block::List(inner) if inner.numbering == Numbering::Bullet));

    let Block::Table(t) = &doc.blocks[4] else { panic!() };
    assert_eq!((t.columns.len(), t.head.len(), t.rows.len(), t.foot.len(), t.label_columns), (3, 1, 2, 1, 1));
    assert_eq!(t.columns[0].width, 0.5);
    assert_eq!(ir::plain(&t.caption), "Cuadro 1");
    let ej = &t.head[0].cells[1];
    assert_eq!((ej.col, ej.col_span, ej.align), (1, 2, Align::Center));
    let caja = &t.rows[0].cells[0];
    assert_eq!((caja.text.as_str(), caja.row_span), ("Caja", 2));
    // La fila de abajo empieza en la columna 1: la 0 la cubre "Caja".
    assert_eq!(t.rows[1].cells.iter().map(|c| c.col).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(t.rows[1].cells[0].value, Some(Value::Num("-582217367".into())));
    assert_eq!(t.rows[1].cells[0].align, Align::Right, "sin alineación propia, la de su columna");
}

#[test]
fn only_the_ast_is_claimed_without_the_binary() {
    let a = PandocAdapter::without_binary();
    assert!(!a.claims(b"{\"origin\": 1}"));
    assert!(!a.claims(b"<!DOCTYPE html><html></html>"), "sin binario, el HTML no es suyo");
    assert!(a.claims(br#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[]}"#));
}

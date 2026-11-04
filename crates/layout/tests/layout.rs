use broker::{Ctx, Reconstructor};
use ir::{BBox, Back, Block, Cell, Document, Glyph, Info, Reason, RenderMode, Row, Stroke, Surface, SurfaceGeometry, Value};
use layout::Reconstruct;
use std::path::Path;
use store::{Lineage, Store};

fn store(name: &str) -> Store {
    let dir = std::env::temp_dir().join(format!("il-layout-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Store::open(dir).unwrap()
}

/// Una palabra como un solo glifo: alcanza para Layout, que corta por huecos.
fn word(text: &str, x0: f32, baseline: f32, size: f32, bold: bool) -> Glyph {
    let w = 0.5 * size * text.chars().count() as f32;
    Glyph {
        text: text.into(),
        bbox: BBox { x0, y0: baseline - size, x1: x0 + w, y1: baseline },
        origin: (x0, baseline),
        size,
        font: if bold { "Arial-Bold".into() } else { "Arial".into() },
        weight: None,
        italic: false,
        angle: 0.0,
        render_mode: RenderMode::Fill,
        color: None,
        object: None,
        confidence: None,
    }
}

/// La celda de la columna `col`, si la fila tiene una ahí.
fn at(row: &Row, col: u32) -> Option<&Cell> {
    row.cells.iter().find(|c| c.col == col)
}

/// Números alineados a la derecha en `right`.
fn num(text: &str, right: f32, baseline: f32) -> Glyph {
    word(text, right - 5.0 * text.chars().count() as f32, baseline, 10.0, false)
}

fn sample() -> SurfaceGeometry {
    let mut g = SurfaceGeometry::new(600.0, 800.0);
    g.glyphs = vec![
        word("Estado", 50.0, 60.0, 16.0, true),
        word("de", 104.0, 60.0, 16.0, true),
        word("resultados", 126.0, 60.0, 16.0, true),
        word("Las", 50.0, 100.0, 10.0, false),
        word("cifras", 70.0, 100.0, 10.0, false),
        word("están", 103.0, 100.0, 10.0, false),
        word("en", 132.0, 100.0, 10.0, false),
        word("pesos.", 146.0, 100.0, 10.0, false),
        word("30/06/2026", 350.0, 140.0, 10.0, false),
        word("30/06/2025", 450.0, 140.0, 10.0, false),
        word("Ventas", 50.0, 160.0, 10.0, false),
        num("1.234.567", 400.0, 160.0),
        num("987.654", 500.0, 160.0),
        word("Costo", 50.0, 175.0, 10.0, false),
        num("(234.567)", 400.0, 175.0),
        num("(87.654)", 500.0, 175.0),
        word("Resultado", 50.0, 195.0, 10.0, true),
        num("1.000.000", 400.0, 195.0),
        num("900.000", 500.0, 195.0),
    ];
    // Raya entre Costo y Resultado.
    g.strokes = vec![Stroke { bbox: BBox { x0: 340.0, y0: 180.0, x1: 500.0, y1: 180.5 }, horizontal: true, filled: true, color: None }];
    g
}

#[test]
fn sample_page_becomes_heading_paragraph_and_table() {
    let l = layout::layout(&sample(), 0, &layout::Profile::default());
    let [Block::Heading(h), Block::Paragraph(p), Block::Table(t)] = &l.blocks[..] else { panic!("{:#?}", l.blocks) };
    assert_eq!((h.body.text.as_str(), h.level), ("Estado de resultados", 0), "el nivel lo decide el documento");
    let f = h.body.dominant().unwrap();
    assert!(f.bold && f.size == 16.0 && f.font == "Arial", "{f:?}");
    assert_eq!(p.text, "Las cifras están en pesos.");
    assert_eq!(p.runs.len(), 1, "un solo formato, un solo tramo");
    assert_eq!(p.format.align, ir::Align::Left);

    assert_eq!(t.columns.len(), 3);
    assert_eq!(t.columns.iter().map(|c| c.align).collect::<Vec<_>>(), [ir::Align::Left, ir::Align::Right, ir::Align::Right]);
    assert!((t.columns.iter().map(|c| c.width).sum::<f32>() - 1.0).abs() < 0.01);
    assert_eq!(t.head.len(), 1);
    assert_eq!(at(&t.head[0], 1).unwrap().value, Some(Value::Date("2026-06-30".into())));
    let labels: Vec<&str> = t.rows.iter().map(|r| at(r, 0).unwrap().text.as_str()).collect();
    assert_eq!(labels, ["Ventas", "Costo", "Resultado"]);
    assert_eq!(at(&t.rows[1], 1).unwrap().value, Some(Value::Num("-234567".into())));
    assert_eq!(at(&t.rows[2], 2).unwrap().value, Some(Value::Num("900000".into())));
    assert!(t.rows[2].format.bold && !t.rows[1].format.bold);
    assert_eq!(t.rows.iter().map(|r| r.format.rules_above).collect::<Vec<_>>(), [0, 0, 1]);
}

#[test]
fn reconstruct_raises_the_document_and_is_deterministic() {
    let s = store("stage");
    let lineage = |h| Lineage { entity: h, generated_by: "test".into(), derived_from: vec![], provenance: None };
    let geometry = s.put_json(&sample(), lineage).unwrap();
    let origin = ir::Hash::of(b"pdf");
    let back = Back {
        ir_version: ir::IR_VERSION,
        origin,
        surfaces: vec![Surface::Drawn { geometry, passes: vec![] }, Surface::Missing { reason: Reason::PageCorrupt }],
        info: Info::default(),
    };
    let back_hash = s.put_json(&back, lineage).unwrap();
    let run = || Reconstruct::new(layout::Profile::default()).raise(back_hash, &Ctx::new(2, &s)).remove(0).unwrap();
    let raised = run();
    assert_eq!((raised.origin, raised.back), (origin, Some(back_hash)));

    // La superficie 0 es el layout de la hoja; la 1, un hueco en su lugar.
    let locals = vec![Ok(layout::layout(&sample(), 0, &layout::Profile::default())), Err(Reason::PageCorrupt)];
    assert_eq!(raised, layout::document::compose(origin, Some(back_hash), locals, &Info::default()));
    assert!(raised.styles.is_empty(), "los estilos los infiere el host");

    // Terminado por el host, como sale del engine.
    let doc: Document = front::Front::new().finish(raised.clone(), front::Declared::Toc(None));
    assert_eq!(doc.check(), Vec::<String>::new());
    assert!(matches!(doc.blocks.last(), Some(Block::Gap { reason: Reason::PageCorrupt, .. })));
    assert_eq!(doc.styles[0].id, "cuerpo");
    assert_eq!(doc.sections.len(), 1);
    assert_eq!(run(), raised, "mismo input, mismo documento");
}

/// La página del spike: el estado de situación financiera de Polledo, si el corpus está.
#[test]
fn polledo_balance_page_matches_spike() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cnv-etl/pdfs/30538748478/2026-06-30_a238f75b-8ae4-4c48-6cda-83adb6d1d515.pdf");
    if !path.exists() {
        eprintln!("corpus no disponible, se saltea");
        return;
    }
    let lib = adapter_pdf::load_pdfium().unwrap();
    let doc = lib.pdfium.load_pdf_from_file(&path, None).unwrap();
    let g = adapter_pdf::extract(&doc.pages().get(3).unwrap()).unwrap();
    let l = layout::layout(&g, 3, &layout::Profile::default());
    let tables: Vec<&ir::Table> = l.blocks.iter().filter_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).collect();
    assert_eq!(tables.len(), 1);
    let t = tables[0];
    assert_eq!((t.columns.len(), t.head.len(), t.rows.len()), (4, 3, 23));
    let text = |r: usize, c: u32| at(&t.rows[r], c).map(|c| c.text.as_str());
    let value = |r: usize, c: u32| at(&t.rows[r], c).and_then(|c| c.value.clone());
    assert_eq!(at(&t.head[1], 2).unwrap().value, Some(Value::Date("2026-06-30".into())));
    // Etiqueta en dos líneas, unida, con su nota y sus importes.
    assert_eq!(text(2, 0), Some("Inversiones en compañías subsidiarias y asociadas contabilizadas por el método de la participación"));
    assert_eq!((value(2, 1), value(2, 2)), (Some(Value::Num("7".into())), Some(Value::Num("57743319".into()))));
    assert_eq!(t.rows[2].format.indent, 1);
    let last = t.rows.last().unwrap();
    assert_eq!(at(last, 0).unwrap().text, "Total del Pasivo y Patrimonio");
    assert!(last.format.bold);
    assert_eq!(last.format.rules_above, 2, "doble raya");
    assert_eq!(value(11, 2), Some(Value::Num("-582217367".into())));
}

#[test]
fn header_cell_over_two_columns_has_span() {
    let mut g = SurfaceGeometry::new(600.0, 800.0);
    g.glyphs = vec![
        // "Período de seis meses" centrada sobre las dos columnas de importes.
        word("Período", 390.0, 120.0, 10.0, false),
        word("de", 428.0, 120.0, 10.0, false),
        word("seis", 441.0, 120.0, 10.0, false),
        word("meses", 464.0, 120.0, 10.0, false),
        word("2026", 380.0, 135.0, 10.0, false),
        word("2025", 480.0, 135.0, 10.0, false),
        word("Ventas", 50.0, 160.0, 10.0, false),
        num("1.234", 400.0, 160.0),
        num("987", 500.0, 160.0),
        word("Costo", 50.0, 175.0, 10.0, false),
        num("(234)", 400.0, 175.0),
        num("(87)", 500.0, 175.0),
        word("Total", 50.0, 190.0, 10.0, false),
        num("1.000", 400.0, 190.0),
        num("900", 500.0, 190.0),
    ];
    let l = layout::layout(&g, 0, &layout::Profile::default());
    let [Block::Table(t)] = &l.blocks[..] else { panic!("{:#?}", l.blocks) };
    assert_eq!(t.head.len(), 2);
    let spanning = at(&t.head[0], 1).unwrap();
    assert_eq!((spanning.text.as_str(), spanning.col_span, spanning.align), ("Período de seis meses", 2, ir::Align::Center));
    assert!(at(&t.head[0], 2).is_none(), "la columna cubierta no tiene celda");
    assert_eq!(at(&t.head[1], 1).unwrap().text, "2026");
}

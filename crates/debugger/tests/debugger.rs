use broker::{Ctx, Reconstructor};
use debugger::{Level, Probes, Subject, documents_of, render};
use ir::{BBox, Back, Glyph, Info, Reason, RenderMode, Stroke, Surface, SurfaceGeometry};
use layout::Reconstruct;
use store::{Lineage, Store};

fn word(text: &str, x0: f32, baseline: f32) -> Glyph {
    let w = 5.0 * text.chars().count() as f32;
    Glyph {
        text: text.into(),
        bbox: BBox { x0, y0: baseline - 10.0, x1: x0 + w, y1: baseline },
        origin: (x0, baseline),
        size: 10.0,
        font: "Arial".into(),
        weight: None,
        italic: false,
        angle: 0.0,
        render_mode: RenderMode::Fill,
        color: None,
        object: None,
        confidence: None,
    }
}

fn stroke(x0: f32, y0: f32, x1: f32, y1: f32) -> Stroke {
    let bbox = BBox { x0, y0, x1, y1 };
    Stroke { bbox, horizontal: bbox.height() <= bbox.width(), filled: true, color: None }
}

/// Una hoja con un título y una tabla con bordes de tres filas: dos columnas separadas por un
/// trazo.
fn page() -> SurfaceGeometry {
    let mut g = SurfaceGeometry::new(600.0, 800.0);
    g.glyphs = vec![
        word("Balance", 50.0, 60.0),
        word("Caja", 60.0, 120.0),
        word("1.000.000", 300.0, 120.0),
        word("Bancos", 60.0, 140.0),
        word("2.000.000", 300.0, 140.0),
        word("Total", 60.0, 160.0),
        word("3.000.000", 300.0, 160.0),
    ];
    g.strokes = vec![stroke(50.0, 100.0, 400.0, 100.5), stroke(50.0, 170.0, 400.0, 170.5), stroke(50.0, 100.0, 50.5, 170.0), stroke(250.0, 100.0, 250.5, 170.0), stroke(399.5, 100.0, 400.0, 170.0)];
    g
}

/// Un store con un original, su backend (una hoja dibujada y una que no) y su documento.
fn stored() -> (Store, ir::Hash) {
    let s = Store::temporary().unwrap();
    let origin = s.put(b"%PDF-1.7 prueba", |h| Lineage { entity: h, generated_by: "ingest-file".into(), derived_from: vec![], provenance: Some("balance.pdf".into()) }).unwrap();
    let from = |parent: ir::Hash, by: &str| {
        let by = by.to_string();
        move |h| Lineage { entity: h, generated_by: by, derived_from: vec![parent], provenance: None }
    };
    let geometry = s.put_json(&page(), from(origin, "adapter-pdf")).unwrap();
    let back = Back { ir_version: ir::IR_VERSION, origin, surfaces: vec![Surface::Drawn { geometry, passes: vec![] }, Surface::Missing { reason: Reason::PageCorrupt }], info: Info::default() };
    let back_hash = s.put_json(&back, from(geometry, "adapter-pdf")).unwrap();
    // Lo que hace el host: levantar, terminar y guardar con el linaje hasta el backend.
    let raised = Reconstruct::new(layout::Profile::default()).raise(back_hash, &Ctx::new(1, &s)).remove(0).unwrap();
    let doc = front::Front::new().finish(raised, front::Declared::Toc(None));
    let doc = s.put_json(&doc, from(back_hash, "layout")).unwrap();
    (s, doc)
}

#[test]
fn finds_the_document_going_down_the_lineage() {
    let (s, doc) = stored();
    let origin = s.get_json::<ir::Document>(&doc).unwrap().origin;
    assert_eq!(documents_of(&s, &origin).unwrap(), vec![doc]);
}

#[test]
fn probes_explain_the_page() {
    let (s, doc) = stored();
    let subject = Subject::open(&s, doc, None).unwrap();
    assert_eq!(subject.provenance.as_deref(), Some("balance.pdf"));
    let findings = Probes::standard().run(&subject);
    let of = |probe: &str, kind: &str| findings.iter().filter(|f| f.probe == probe && f.kind == kind).collect::<Vec<_>>();

    assert_eq!(of("lineage", "chain").len(), 1);
    // La hoja 2 no se dibujó.
    let missing = of("geometry", "missing");
    assert_eq!((missing.len(), missing[0].page, missing[0].level), (1, Some(2), Level::Error));
    // El marco de la tabla es una región. La lectura por números pone el borde de columna donde
    // terminan los números y no donde está el trazo: la grilla gana por el criterio `columns`.
    assert!(of("segmentation", "frame").iter().any(|f| f.message.ends_with("región")));
    let decision = of("strategies", "decision");
    assert_eq!((decision[0].data["verdict"]["kind"].as_str(), decision[0].data["winner"].as_str()), (Some("decided"), Some("lattice")));
    assert!(of("strategies", "faults").is_empty(), "la ganadora no tiene faltas");
    let table = of("tables", "table");
    assert_eq!(table[0].data["valued"], 3);

    // Las salidas: JSONL que se vuelve a leer, texto y resumen.
    let mut buf = Vec::new();
    render::jsonl(&mut buf, &findings).unwrap();
    let back: Vec<debugger::Finding> = String::from_utf8(buf).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(back, findings);
    let mut text = Vec::new();
    render::text(&mut text, &subject, &findings).unwrap();
    assert!(String::from_utf8(text).unwrap().contains("-- página 1"));
    let mut summary = render::Summary::default();
    summary.add(&subject, &findings);
    assert_eq!(summary.winners.get("lattice"), Some(&1));
}

#[test]
fn pages_filter_what_the_probes_look_at() {
    let (s, doc) = stored();
    let subject = Subject::open(&s, doc, debugger::parse_pages("2")).unwrap();
    let findings = Probes::only(&["geometry", "strategies"]).run(&subject);
    assert!(findings.iter().all(|f| f.page == Some(2)));
}

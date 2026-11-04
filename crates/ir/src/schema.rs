//! Los contratos como JSON Schema: lo que permite implementar un adaptador o un consumidor
//! sin depender de estos tipos de Rust.

use crate::{Adapted, Back, Document, Lineage, SurfaceGeometry, Toc, Unresolved};

/// `(archivo, esquema)` de cada contrato, tal como se versionan en `schema/` en la raíz del
/// repositorio.
pub fn schemas() -> Vec<(&'static str, String)> {
    let pretty = |s: schemars::Schema| serde_json::to_string_pretty(&s).expect("un esquema siempre serializa") + "\n";
    vec![
        ("front.schema.json", pretty(schemars::schema_for!(Document))),
        ("back.schema.json", pretty(schemars::schema_for!(Back))),
        ("toc.schema.json", pretty(schemars::schema_for!(Toc))),
        ("geometry.schema.json", pretty(schemars::schema_for!(SurfaceGeometry))),
        ("adapted.schema.json", pretty(schemars::schema_for!(Adapted))),
        ("unresolved.schema.json", pretty(schemars::schema_for!(Unresolved))),
        ("lineage.schema.json", pretty(schemars::schema_for!(Lineage))),
    ]
}

/// Un documento de ejemplo con cada tipo de bloque, estilos, una sección con encabezado, una
/// nota y una tabla con una celda que abarca dos filas. Es `schema/example.front.json`.
pub fn example() -> Document {
    use crate::*;
    let bbox = || BBox { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
    let format = || ParagraphFormat { align: Align::Justify, indent: Indent { left: 0.0, right: 0.0, first_line: 12.0 }, space_before: 0.0, space_after: 6.0, line_height: 1.15 };
    let arial = |size: f32| CharFormat { font: "Arial".into(), size, ..Default::default() };
    let para = |text: &str| Block::Paragraph(TextBlock::plain(text, "cuerpo", format(), arial(9.0), Source::on(0, bbox())));

    let mut across = Source::on(0, bbox());
    across.regions.push(Region::Surface { surface: 1, bbox: Some(bbox()) });
    let heading = Block::Heading(Heading { level: 1, body: TextBlock::plain("Balance", "encabezado-1", format(), CharFormat { bold: true, ..arial(11.0) }, Source::on(0, bbox())) });
    let mut called = TextBlock::plain("Las cifras están en pesos¹", "cuerpo", format(), arial(9.0), Source::on(0, bbox()));
    called.runs = vec![
        Run::new(20, arial(9.0)),
        Run { link: Some("https://www.cnv.gov.ar".into()), ..Run::new(5, CharFormat { bold: true, underline: true, ..arial(9.0) }) },
        Run { note: Some("n1".into()), ..Run::new(1, CharFormat { script: Script::Super, ..arial(6.0) }) },
    ];
    let mut ocr = TextBlock::plain("Sello", "cuerpo", format(), arial(9.0), Source::on(1, bbox()));
    ocr.angle = Some(90.0);
    ocr.runs[0].confidence = Some(0.71);
    ocr.confidence = Some(0.71);

    let cell = |text: &str| Cell::new(0, Align::Right, vec![para(text)]);
    let mut head = vec![Row { format: RowFormat::default(), cells: vec![Cell { col_span: 2, align: Align::Center, valign: VAlign::Bottom, ..cell("Ejercicio") }] }];
    let mut rows = vec![
        Row { format: RowFormat::default(), cells: vec![Cell { row_span: 2, align: Align::Left, ..cell("Caja") }, cell("$ 1.234"), cell("12,5%")] },
        Row { format: RowFormat { bold: true, indent: 1, rules_above: 2 }, cells: vec![Cell { fill: Some("#D9D9D9".into()), ..cell("(582.217.367)") }, cell("30/06/2026")] },
    ];
    head[0].cells[0].col = 1;
    assign_columns(&mut rows.iter_mut().collect::<Vec<_>>(), 3);
    let column = |align, width| Column { align, width };
    let style = |id: &str, name: &str, kind, based_on: Option<&str>, char| Style { id: id.into(), name: name.into(), kind, based_on: based_on.map(Into::into), origin: StyleOrigin::Inferred, format: format(), char };

    let mut d = Document::new(Hash::of(b"pdf"), Some(Hash::of(b"back")));
    d.meta = Meta {
        title: Some(Text { text: "Estados contables".into(), runs: vec![Run::new(17, CharFormat { bold: true, ..arial(16.0) })], source: Source::on(0, bbox()) }),
        subtitle: None,
        authors: vec!["Ernst y Young".into()],
        date: Some("2026-08-31".into()),
        subject: Some("Estados contables al 30 de junio de 2026".into()),
        keywords: vec!["balance".into()],
    };
    d.styles = vec![
        style("cuerpo", "Cuerpo", StyleKind::Paragraph, None, arial(9.0)),
        style("encabezado-1", "Encabezado 1", StyleKind::Paragraph, Some("cuerpo"), CharFormat { bold: true, ..arial(11.0) }),
        style("tabla", "Tabla", StyleKind::Table, Some("cuerpo"), arial(8.0)),
    ];
    d.blocks = vec![
        heading,
        Block::Paragraph(called),
        Block::List(List { ordered: true, start: 1, numbering: Numbering::LowerAlpha, delimiter: Delimiter::Paren, items: vec![vec![para("Caja y bancos")], vec![para("Inversiones")]], source: Source::on(0, bbox()) }),
        Block::Table(Table {
            style: "tabla".into(),
            columns: vec![column(Align::Left, 0.5), column(Align::Right, 0.25), column(Align::Right, 0.25)],
            label_columns: 1,
            head,
            rows,
            foot: vec![],
            caption: vec![para("Cuadro 1: disponibilidades")],
            rules_below: 2,
            source: across,
        }),
        Block::Rule { source: Source::on(1, bbox()) },
        Block::Figure(Figure { image: Some(Hash::of(b"png")), caption: vec![], source: Source::on(1, bbox()) }),
        Block::Paragraph(ocr),
        Block::Gap { reason: Reason::Other("unmapped_font".into()), source: Source::whole(2) },
    ];
    d.sections = vec![Section {
        from: 0,
        page: PageSize { width: 595.0, height: 842.0 },
        margins: Margins { top: 72.0, right: 56.0, bottom: 72.0, left: 56.0 },
        columns: 1,
        headers: vec![Furniture { on: FurnitureOn::All, blocks: vec![para("PGA VALORES S.A.")] }],
        footers: vec![],
    }];
    d.notes = vec![Note { id: "n1".into(), place: NotePlace::Foot, blocks: vec![para("Moneda homogénea.")], source: Source::on(0, bbox()) }];
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use std::path::PathBuf;

    fn dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schema")
    }

    /// Lo versionado coincide con los tipos. Para regenerarlo después de cambiar un contrato:
    /// `UPDATE_SCHEMAS=1 cargo test -p ir`.
    fn versioned(file: &str, content: &str) {
        let path = dir().join(file);
        if std::env::var_os("UPDATE_SCHEMAS").is_some() {
            std::fs::create_dir_all(dir()).unwrap();
            std::fs::write(&path, content).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        assert!(have == content, "{file} no coincide con los tipos: correr `UPDATE_SCHEMAS=1 cargo test -p ir` y revisar el cambio");
    }

    #[test]
    fn versioned_schemas_match_the_types() {
        for (file, schema) in schemas() {
            versioned(file, &schema);
        }
    }

    #[test]
    fn versioned_example_matches_the_types() {
        versioned("example.front.json", &(serde_json::to_string_pretty(&example()).unwrap() + "\n"));
    }

    /// El ejemplo cumple también lo que el esquema no puede expresar.
    #[test]
    fn example_passes_the_checks() {
        assert_eq!(example().check(), Vec::<String>::new());
    }

    fn bbox() -> BBox {
        BBox { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 }
    }

    fn back() -> Back {
        Back {
            ir_version: IR_VERSION,
            origin: Hash::of(b"pdf"),
            surfaces: vec![
                Surface::Drawn { geometry: Hash::of(b"g0"), passes: vec![PassRun { pass: "ocr".into(), version: "0.1.0".into(), model: None }] },
                Surface::Missing { reason: Reason::PageCorrupt },
            ],
            info: Info { title: Some("Balance".into()), ..Default::default() },
        }
    }

    fn geometry() -> SurfaceGeometry {
        let mut g = SurfaceGeometry::new(595.0, 842.0);
        g.glyphs.push(Glyph {
            text: "A".into(),
            bbox: bbox(),
            origin: (0.0, 9.0),
            size: 10.0,
            font: "Arial".into(),
            weight: Some(700),
            italic: false,
            angle: 90.0,
            render_mode: RenderMode::Invisible,
            color: Some([0, 0, 0, 255]),
            object: Some(0),
            confidence: Some(0.8),
        });
        g.strokes.push(Stroke { bbox: bbox(), horizontal: true, filled: false, color: None });
        g.fills.push(Fill { bbox: bbox(), color: None });
        g.images.push(ImageBox { bbox: bbox(), image: Some(Hash::of(b"png")) });
        g.links.push(LinkBox { bbox: bbox(), uri: "https://www.cnv.gov.ar".into() });
        g
    }

    /// Lo que serializan los tipos lo acepta su esquema: el esquema no es solo documentación.
    #[test]
    fn serialized_examples_validate_against_their_schema() {
        let examples = [
            ("front.schema.json", serde_json::to_value(example()).unwrap()),
            ("back.schema.json", serde_json::to_value(back()).unwrap()),
            (
                "toc.schema.json",
                serde_json::to_value(Toc {
                    entries: vec![
                        TocEntry { title: "Estados contables".into(), level: 1, target: Some(Region::Surface { surface: 0, bbox: None }) },
                        TocEntry { title: "Anexo".into(), level: 9, target: None },
                    ],
                })
                .unwrap(),
            ),
            ("geometry.schema.json", serde_json::to_value(geometry()).unwrap()),
            ("adapted.schema.json", serde_json::to_value(Adapted::Front { document: Box::new(example()), declared: [(0, Role::Title)].into() }).unwrap()),
            ("adapted.schema.json", serde_json::to_value(Adapted::Back { back: Hash::of(b"back"), toc: None }).unwrap()),
            ("unresolved.schema.json", serde_json::to_value(Unresolved::new("layout", Hash::of(b"g0"), Reason::AmbiguousReadingOrder, "").on_surface(3)).unwrap()),
        ];
        let schemas: std::collections::HashMap<_, _> = schemas().into_iter().collect();
        for (file, instance) in examples {
            let schema: serde_json::Value = serde_json::from_str(&schemas[file]).unwrap();
            let validator = jsonschema::validator_for(&schema).unwrap();
            let errors: Vec<String> = validator.iter_errors(&instance).map(|e| format!("{} en {}", e, e.instance_path())).collect();
            assert!(errors.is_empty(), "{file}: {errors:#?}");
        }
        // Y rechaza lo que no cumple el contrato.
        let front: serde_json::Value = serde_json::from_str(&schemas["front.schema.json"]).unwrap();
        let rejects = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut bad = serde_json::to_value(example()).unwrap();
            edit(&mut bad);
            !jsonschema::validator_for(&front).unwrap().is_valid(&bad)
        };
        assert!(rejects(&|d| d["blocks"][0]["kind"] = "page".into()));
        assert!(rejects(&|d| d["blocks"][0]["level"] = 7.into()), "más de MAX_LEVEL niveles");
        assert!(rejects(&|d| d["blocks"][1]["runs"][0]["color"] = "rojo".into()), "color que no es #RRGGBB");
        assert!(rejects(&|d| d["front_version"] = 4.into()), "la versión es [mayor, menor]");
    }
}

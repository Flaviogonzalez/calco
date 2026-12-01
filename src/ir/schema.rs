use crate::ir::{Document, Geometry};

/// Each contract's file name and JSON Schema, as versioned in `schema/`.
pub fn schemas() -> Vec<(&'static str, String)> {
    let pretty = |s: schemars::Schema| serde_json::to_string_pretty(&s).expect("a schema always serializes") + "\n";
    vec![
        ("document.schema.json", pretty(schemars::schema_for!(Document))),
        ("geometry.schema.json", pretty(schemars::schema_for!(Geometry))),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::*;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    #[test]
    fn versioned_schemas_match_the_types() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("schema");
        for (file, content) in schemas() {
            let path = dir.join(file);
            if std::env::var_os("UPDATE_SCHEMAS").is_some() {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, &content).unwrap();
                continue;
            }
            let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
            assert!(have == content, "{file} does not match the types: run `UPDATE_SCHEMAS=1 cargo test` and review the diff");
        }
    }

    #[test]
    fn a_document_round_trips_with_one_shape_per_field() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        let word = Word {
            text: "Activo".into(),
            bbox,
            size: 9.0,
            font: "Arial".into(),
            bold: true,
            italic: false,
            color: [0, 0, 0],
            source: Source::Ocr,
            confidence: 0.91,
        };
        let normal = Normal {
            width: 100.0,
            height: 100.0,
            lines: vec![Line { angle: 0.0, baseline: 10.0, bbox, words: vec![word] }],
            strokes: vec![],
            fills: vec![],
            images: vec![],
            links: vec![],
        };
        let mut m = BTreeMap::new();
        m.insert("glyphs".to_string(), 0.0);
        let doc = Document {
            version: VERSION,
            info: Info::default(),
            surfaces: vec![
                Surface::drawn(0, normal, vec![Step::new("signals").measures(m), Step::new("tesseract").note("read upright")]),
                Surface::missing(1, Failure::new(Reason::PageCorrupt, "pdfium did not return the page"), vec![]),
            ],
        };
        let json = serde_json::to_string(&doc).unwrap();
        assert!(json.contains(r#""source":"ocr""#), "{json}");
        assert!(json.contains(r#"{"kind":"missing","reason":"page_corrupt","detail":"pdfium did not return the page"}"#), "{json}");
        assert!(!json.contains("null"), "no field is null: {json}");
        assert_eq!(serde_json::from_str::<Document>(&json).unwrap(), doc);
    }
}

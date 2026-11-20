//! Los contratos como JSON Schema: lo que permite implementar un adaptador o un consumidor
//! sin depender de estos tipos de Rust.

use crate::{Adapted, Back, BackReady, Lineage, NormalSurface, Normalized, SurfaceGeometry, Unresolved};

/// `(archivo, esquema)` de cada contrato, tal como se versionan en `schema/` en la raíz del
/// repositorio.
pub fn schemas() -> Vec<(&'static str, String)> {
    let pretty = |s: schemars::Schema| serde_json::to_string_pretty(&s).expect("un esquema siempre serializa") + "\n";
    vec![
        ("back.schema.json", pretty(schemars::schema_for!(Back))),
        ("normalized.schema.json", pretty(schemars::schema_for!(Normalized))),
        ("normal-surface.schema.json", pretty(schemars::schema_for!(NormalSurface))),
        ("back-ready.schema.json", pretty(schemars::schema_for!(BackReady))),
        ("geometry.schema.json", pretty(schemars::schema_for!(SurfaceGeometry))),
        ("adapted.schema.json", pretty(schemars::schema_for!(Adapted))),
        ("unresolved.schema.json", pretty(schemars::schema_for!(Unresolved))),
        ("lineage.schema.json", pretty(schemars::schema_for!(Lineage))),
    ]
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

    pub(super) fn normal() -> NormalSurface {
        let word = NormalWord { text: "Caja".into(), bbox: bbox(), size: 9.0, font: "Arial".into(), bold: false, italic: false, color: [0, 0, 0], ocr: true, confidence: 0.8 };
        NormalSurface {
            normal_version: NORMAL_VERSION,
            width: 595.0,
            height: 842.0,
            lines: vec![NormalLine { angle: 0.0, baseline: 9.0, bbox: bbox(), words: vec![word] }],
            strokes: vec![],
            fills: vec![],
            images: vec![],
            links: vec![],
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
            ("back.schema.json", serde_json::to_value(back()).unwrap()),
            ("geometry.schema.json", serde_json::to_value(geometry()).unwrap()),
            ("normal-surface.schema.json", serde_json::to_value(normal()).unwrap()),
            (
                "normalized.schema.json",
                serde_json::to_value(Normalized {
                    normal_version: NORMAL_VERSION,
                    origin: Hash::of(b"pdf"),
                    back: Hash::of(b"back"),
                    surfaces: vec![NormalRef::Drawn { normal: Hash::of(b"n0") }, NormalRef::Missing { reason: Reason::PageCorrupt }],
                })
                .unwrap(),
            ),
            ("adapted.schema.json", serde_json::to_value(Adapted::Back { back: Hash::of(b"back") }).unwrap()),
            ("unresolved.schema.json", serde_json::to_value(Unresolved::new("adapter-pdf", Hash::of(b"g0"), Reason::NoTextLayer, "").on_surface(3)).unwrap()),
        ];
        let schemas: std::collections::HashMap<_, _> = schemas().into_iter().collect();
        for (file, instance) in examples {
            let schema: serde_json::Value = serde_json::from_str(&schemas[file]).unwrap();
            let validator = jsonschema::validator_for(&schema).unwrap();
            let errors: Vec<String> = validator.iter_errors(&instance).map(|e| format!("{} en {}", e, e.instance_path())).collect();
            assert!(errors.is_empty(), "{file}: {errors:#?}");
        }
        // Y rechaza lo que no cumple el contrato.
        let normal: serde_json::Value = serde_json::from_str(&schemas["normal-surface.schema.json"]).unwrap();
        let mut bad = serde_json::to_value(super::tests::normal()).unwrap();
        bad["lines"][0]["words"][0]["color"] = "negro".into();
        assert!(!jsonschema::validator_for(&normal).unwrap().is_valid(&bad), "color que no es [r, g, b]");
    }
}

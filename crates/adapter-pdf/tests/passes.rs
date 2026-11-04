use broker::Ctx;
use ir::{BBox, Glyph, Reason, RenderMode, Surface, SurfaceGeometry};
use adapter_pdf::passes::{Pass, Passes, Registry, SurfaceJob};
use std::collections::BTreeMap;
use store::{Lineage, Store};

fn store(name: &str) -> Store {
    let dir = std::env::temp_dir().join(format!("il-passes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Store::open(dir).unwrap()
}

fn page(store: &Store, patterns: &[&str]) -> SurfaceJob {
    let raw = store
        .put_json(&SurfaceGeometry::new(100.0, 100.0), |h| Lineage { entity: h, generated_by: "test".into(), derived_from: vec![], provenance: None })
        .unwrap();
    SurfaceJob {
        origin: ir::Hash::of(b"pdf"),
        surface: 2,
        raw_geometry: raw,
        measures: BTreeMap::new(),
        patterns: patterns.iter().map(|s| s.to_string()).collect(),
    }
}

/// Agrega una palabra, como haría un OCR.
struct FakeOcr;
impl Pass for FakeOcr {
    fn name(&self) -> &str {
        "fake_ocr"
    }
    fn version(&self) -> &str {
        "1"
    }
    fn model(&self) -> Option<String> {
        Some("modelo-x".into())
    }
    fn apply(&self, _: &SurfaceJob, mut g: SurfaceGeometry, _: &Ctx) -> Result<SurfaceGeometry, (Reason, String)> {
        let bbox = BBox { x0: 1.0, y0: 1.0, x1: 20.0, y1: 10.0 };
        g.glyphs.push(Glyph {
            text: "hola".into(),
            bbox,
            origin: (1.0, 10.0),
            size: 9.0,
            font: "ocr".into(),
            weight: None,
            italic: false,
            angle: 0.0,
            render_mode: RenderMode::Fill,
            color: None,
            object: None,
            confidence: Some(0.9),
        });
        Ok(g)
    }
}

#[test]
fn page_without_patterns_keeps_raw_geometry() {
    let s = store("clean");
    let p = page(&s, &[]);
    let out = Passes::new(Registry::standard(None)).run(p.clone(), &Ctx::new(1, &s));
    assert!(matches!(&out[..], [Ok(Surface::Drawn { geometry, passes })] if *geometry == p.raw_geometry && passes.is_empty()));
}

#[test]
fn downstream_patterns_do_not_touch_the_ir() {
    let s = store("downstream");
    let p = page(&s, &["loose_glyphs", "invisible_text_over_image"]);
    let out = Passes::new(Registry::standard(None)).run(p.clone(), &Ctx::new(1, &s));
    assert!(matches!(&out[..], [Ok(Surface::Drawn { geometry, .. })] if *geometry == p.raw_geometry));
}

#[test]
fn uncovered_pattern_goes_to_quarantine_with_its_surface() {
    let s = store("uncovered");
    let p = page(&s, &["no_text_layer"]);
    let out = Passes::new(Registry::standard(None)).run(p.clone(), &Ctx::new(1, &s));
    let [Err(u)] = &out[..] else { panic!("{out:?}") };
    assert_eq!(u.reason, Reason::PatternWithoutPass);
    assert_eq!(u.surface, Some(p.surface));
    assert_eq!(u.detail, "no_text_layer");
}

#[test]
fn pass_output_is_new_blob_with_lineage_and_run_record() {
    let s = store("ocr");
    let p = page(&s, &["no_text_layer"]);
    let out = Passes::new(Registry::standard(Some(Box::new(FakeOcr)))).run(p.clone(), &Ctx::new(1, &s));
    let [Ok(Surface::Drawn { geometry, passes })] = &out[..] else { panic!("{out:?}") };
    assert_ne!(*geometry, p.raw_geometry);
    assert_eq!(passes.len(), 1);
    assert_eq!((passes[0].pass.as_str(), passes[0].model.as_deref()), ("fake_ocr", Some("modelo-x")));
    let lineage = s.lineage(geometry).unwrap();
    assert_eq!(lineage.derived_from, vec![p.raw_geometry]);
    assert!(lineage.generated_by.contains("fake_ocr@1"), "{}", lineage.generated_by);
    let ir: SurfaceGeometry = s.get_json(geometry).unwrap();
    assert_eq!(ir.glyphs[0].confidence, Some(0.9));
}

#![cfg(feature = "policy")]

#[allow(dead_code)]
#[path = "../src/pdf/fixtures.rs"]
mod fixtures;
use calco::events::Discard;
use calco::lexicon::Lexicon;
use calco::pdf::{Pdfium, revisions};
use calco::rules::Policy;
use calco::runner::{self, Engine};
use fixtures::*;
use std::sync::OnceLock;

fn pdfium() -> &'static Pdfium {
    static LIB: OnceLock<Pdfium> = OnceLock::new();
    LIB.get_or_init(|| Pdfium::load().expect("pdfium (vendor/fetch-pdfium.sh or PDFIUM_LIB_DIR)"))
}

fn read(name: &str, bytes: &[u8]) -> serde_json::Value {
    let engine = Engine {
        pdfium: pdfium(),
        ocr: Err(calco::Error::NotFound("OCR is disabled in golden tests".into())),
        policy: Policy::default(),
        lexicon: Lexicon::default(),
    };
    let mut value = match runner::open(engine.pdfium, bytes, name, &Discard) {
        Ok(doc) => serde_json::to_value(engine.document(&doc, name, 1, &Discard).0).unwrap(),
        Err(failure) => serde_json::to_value(failure).unwrap(),
    };
    round(&mut value, 1000.0);
    value
}

fn round(value: &mut serde_json::Value, scale: f64) {
    match value {
        serde_json::Value::Number(n) if n.is_f64() => {
            let x = (n.as_f64().unwrap() * scale).round() / scale;
            *value = serde_json::json!(x + 0.0);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|v| round(v, scale)),
        serde_json::Value::Object(fields) => {
            for (key, v) in fields {
                let font_dependent = matches!(key.as_str(), "y0" | "y1" | "baseline");
                round(v, if font_dependent { 1.0 } else { scale });
            }
        }
        _ => {}
    }
}

macro_rules! golden {
    ($name:ident, $bytes:expr) => {
        #[test]
        fn $name() {
            insta::assert_json_snapshot!(read(stringify!($name), &$bytes), { ".surfaces[].trace[0].by" => "[pdfium]" });
        }
    };
}

golden!(native_text, text_pdf(0));
golden!(rotated_page, text_pdf(90));
golden!(link, pdf_with_link("https://example.com"));
golden!(scan, scan_pdf());
golden!(text_as_curves, curves_pdf());
golden!(private_use_font, pdf_with_to_unicode(PRIVATE_USE_TO_UNICODE));
golden!(empty_page, minimal_pdf(""));
golden!(two_revisions, append_page_update(minimal_pdf("")));
golden!(broken_file, *b"%PDF-1.4\nthis is not a pdf");

#![cfg(feature = "pdf")]

use calco::ir::Reason;
#[allow(dead_code)]
#[path = "../src/pdf/fixtures.rs"]
mod fixtures;
use calco::pdf::{CollidedFonts, Doc, Pdfium, collided_glyphs, font_maps, revisions};
use calco::{Kind, signals, sniff};
use fixtures::*;
use std::sync::OnceLock;

fn pdfium() -> &'static Pdfium {
    static LIB: OnceLock<Pdfium> = OnceLock::new();
    LIB.get_or_init(|| Pdfium::load().expect("pdfium (vendor/fetch-pdfium.sh or PDFIUM_LIB_DIR)"))
}

#[test]
fn revisions_and_garbage() {
    let lib = pdfium();
    let original = minimal_pdf("");
    let signed = append_update(original.clone());
    let doc = Doc::open(lib, &signed).unwrap();
    assert_eq!(doc.revisions().updates(), 1);
    assert_eq!(doc.revisions().original(&signed), Some(&original[..]));
    assert_eq!(Doc::open(lib, &original).unwrap().revisions().original(&original), None);

    let grown = append_page_update(minimal_pdf(""));
    let doc = Doc::open(lib, &grown).unwrap();
    assert_eq!(doc.pages(), 2);
    assert_eq!(Doc::open(lib, doc.revisions().original(&grown).unwrap()).unwrap().pages(), 1);

    let err = Doc::open(lib, b"%PDF-1.4\nthis is not a pdf").err().unwrap();
    assert_eq!(err.reason, Reason::BrokenFile);

    let mut junk_first = b"\r\n\r\n".to_vec();
    junk_first.extend(minimal_pdf("x"));
    assert_eq!(sniff(&junk_first), Kind::Pdf);
}

#[test]
fn one_geometry_per_page() {
    let doc = Doc::open(pdfium(), &minimal_pdf("")).unwrap();
    assert_eq!((doc.pages(), doc.pdf_version()), (1, "1.7"));
    let g = doc.geometry(0).unwrap();
    assert_eq!((g.width, g.height, g.glyphs.len()), (200.0, 200.0, 0));
    assert!(doc.engine().starts_with("pdfium "));
    assert_eq!(doc.geometry(5).unwrap_err().reason, Reason::PageCorrupt);
    let img = doc.render(0, 72).unwrap();
    assert_eq!((img.width, img.height), (200, 200));
}

#[test]
fn same_pdf_gives_same_geometry() {
    let bytes = append_page_update(minimal_pdf("x"));
    let run = || {
        let doc = Doc::open(pdfium(), &bytes).unwrap();
        (0..doc.pages()).map(|i| serde_json::to_string(&doc.geometry(i).unwrap()).unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}

#[test]
fn colliding_to_unicode_is_measured() {
    let pdf = pdf_with_to_unicode(COLLIDING_TO_UNICODE);
    let doc = Doc::open(pdfium(), &pdf).unwrap();
    let g = doc.geometry(0).unwrap();
    let text: String = g.glyphs.iter().map(|x| x.text.as_str()).collect();
    assert_eq!(text, "abcdefghijklmnopabcdefghijklmnop");
    let s = signals::measure(&g);
    assert_eq!((s.glyphs, s.unmapped), (32, 0));
    assert_eq!(collided_glyphs(&g, doc.collided_fonts()), 32);
    assert_eq!(collided_glyphs(&g, &CollidedFonts::from_maps(&font_maps(&pdf))), 32);
}

#[test]
fn uri_links_reach_the_geometry() {
    let doc = Doc::open(pdfium(), &pdf_with_link("https://example.com")).unwrap();
    let g = doc.geometry(0).unwrap();
    assert_eq!(g.links.len(), 1);
    assert_eq!((g.links[0].bbox.y0, g.links[0].bbox.y1, g.links[0].uri.as_str()), (90.0, 110.0, "https://example.com"));
}

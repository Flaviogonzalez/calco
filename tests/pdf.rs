//! La librería contra PDFs reales: fixtures armados a mano y, si el corpus (`../corpus`, en `GitHub/cnv/`) está al
//! lado de este repo, páginas del corpus.

#![cfg(feature = "pdf")]

use instant_layer::ir::Reason;
use instant_layer::pdf::fixtures::*;
use instant_layer::pdf::{CollidedFonts, Doc, Pdfium, collided_glyphs, font_maps};
use instant_layer::{Kind, signals, sniff};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn pdfium() -> &'static Pdfium {
    static LIB: OnceLock<Pdfium> = OnceLock::new();
    LIB.get_or_init(|| Pdfium::load().expect("pdfium (vendor/fetch-pdfium.sh o PDFIUM_LIB_DIR)"))
}

fn corpus(rel: &str) -> Option<Vec<u8>> {
    let p: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../corpus").join(rel);
    std::fs::read(p).map_err(|_| eprintln!("corpus no disponible, se saltea")).ok()
}

#[test]
fn revisions_and_garbage() {
    let lib = pdfium();
    // Una firma: una actualización que no cambia páginas. El original se puede abrir aparte.
    let original = minimal_pdf("");
    let signed = append_update(original.clone());
    let doc = Doc::open(lib, &signed).unwrap();
    assert_eq!(doc.revisions().updates(), 1);
    assert_eq!(doc.revisions().original(&signed), Some(&original[..]));
    assert_eq!(Doc::open(lib, &original).unwrap().revisions().original(&original), None);

    // Una actualización que agrega una página.
    let grown = append_page_update(minimal_pdf(""));
    let doc = Doc::open(lib, &grown).unwrap();
    assert_eq!(doc.pages(), 2);
    assert_eq!(Doc::open(lib, doc.revisions().original(&grown).unwrap()).unwrap().pages(), 1);

    // Basura con encabezado de PDF: pdfium no la abre.
    let err = Doc::open(lib, b"%PDF-1.4\nesto no es un pdf").err().unwrap();
    assert_eq!(err.reason, Reason::BrokenFile);

    // Basura antes del encabezado se tolera.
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

const POLLEDO: &str = "30538748478/2026-06-30_a238f75b-8ae4-4c48-6cda-83adb6d1d515.pdf";

/// La página del spike.
#[test]
fn polledo_balance_page_matches_spike() {
    let Some(bytes) = corpus(POLLEDO) else { return };
    let doc = Doc::open(pdfium(), &bytes).unwrap();
    let original = doc.revisions().original(&bytes).map(|o| Doc::open(pdfium(), o).unwrap());
    let doc = original.as_ref().unwrap_or(&doc);
    assert_eq!(doc.pages(), 17);
    let g = doc.geometry(3).unwrap();
    // Mismas cifras que el spike: 1.616 glifos reales (159 son espacios) en 321 objetos de texto.
    let s = signals::measure(&g);
    assert_eq!((s.glyphs, s.text_objects), (1457, 321));
    assert_eq!(g.glyphs.len(), 1616);
    assert!(g.glyphs.iter().any(|x| x.text == "7" && x.bold), "la nota 7 está en negrita");
    assert_eq!(g.strokes.iter().filter(|x| x.horizontal && x.filled).count(), 40);
}

/// La misma entrada da la misma salida.
#[test]
fn same_pdf_gives_same_geometry() {
    let bytes = corpus(POLLEDO).unwrap_or_else(|| minimal_pdf(""));
    let run = || {
        let doc = Doc::open(pdfium(), &bytes).unwrap();
        (0..doc.pages()).map(|i| serde_json::to_string(&doc.geometry(i).unwrap()).unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}

/// OCR real sobre un escaneo del corpus. Se saltea si falta Tesseract o el corpus.
#[cfg(feature = "tesseract")]
#[test]
fn tesseract_reads_a_scanned_page() {
    use instant_layer::ir::Source;
    use instant_layer::tesseract::{self, Mode, Tesseract};
    let Some(bytes) = corpus("30709060836/2026-06-30_f00774e2-8cf7-41cd-a708-58064842a8cf.pdf") else { return };
    let ocr = match Tesseract::discover("spa") {
        Ok(o) => o,
        Err(e) => return eprintln!("se saltea: {e}"),
    };
    assert!(ocr.model().contains("spa.traineddata@"));
    let doc = Doc::open(pdfium(), &bytes).unwrap();
    let run = || {
        let mut g = doc.geometry(0).unwrap();
        let read = ocr.read_oriented(&doc.render(0, ocr.dpi()).unwrap()).unwrap();
        tesseract::apply(&mut g, read.words, Mode::Add);
        g
    };
    let g = run();
    let words: Vec<_> = g.glyphs.iter().filter(|x| x.source == Source::Ocr).collect();
    assert!(words.len() > 30, "solo {} palabras", words.len());
    assert!(words.iter().all(|w| w.bbox.x1 <= g.width + 1.0 && w.bbox.y1 <= g.height + 1.0), "palabras fuera de la página");
    let mut conf: Vec<f32> = words.iter().map(|w| w.confidence).collect();
    conf.sort_by(f32::total_cmp);
    assert!(conf[conf.len() / 2] > 0.6, "mediana de confianza {}", conf[conf.len() / 2]);
    assert_eq!(run(), g, "determinista");
}

/// Una fuente cuyo `ToUnicode` manda dos códigos a cada letra: pdfium la lee como texto válido
/// ("abc…abc…"), y lopdf la ve.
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

/// Un vínculo `/URI` llega a la geometría en el espacio de visualización.
#[test]
fn uri_links_reach_the_geometry() {
    let doc = Doc::open(pdfium(), &pdf_with_link("https://www.cnv.gov.ar")).unwrap();
    let g = doc.geometry(0).unwrap();
    assert_eq!(g.links.len(), 1);
    assert_eq!((g.links[0].bbox.y0, g.links[0].bbox.y1, g.links[0].uri.as_str()), (90.0, 110.0, "https://www.cnv.gov.ar"));
}

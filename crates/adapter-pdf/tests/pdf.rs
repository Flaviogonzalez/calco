//! El adaptador de PDF contra pdfium real. Necesita `vendor/pdfium` (o `$PDFIUM_LIB_DIR`).

use adapter_pdf::fixtures::{COLLIDING_TO_UNICODE, append_page_update, append_update, minimal_pdf, pdf_with_outlines, pdf_with_to_unicode};
use adapter_pdf::{CollidedFonts, PdfAdapter, PdfiumLib, font_maps, load_pdfium, measure};
use broker::{Adapted, Adapter, Ctx};
use ir::{Back, BlobStored, Hash, OpaqueMeta, Reason, Region, Surface, SurfaceGeometry, Toc, Unresolved};
use std::path::Path;
use std::sync::OnceLock;
use store::{Lineage, Store};

fn store(name: &str) -> Store {
    let dir = std::env::temp_dir().join(format!("il-adapter-pdf-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Store::open(dir).unwrap()
}

fn ingest(store: &Store, bytes: &[u8]) -> BlobStored {
    let blob = store.put(bytes, |h| Lineage { entity: h, generated_by: "test".into(), derived_from: vec![], provenance: None }).unwrap();
    let mut meta = OpaqueMeta::new();
    meta.insert("fuente".into(), "prueba".into());
    BlobStored { blob, size: bytes.len() as u64, declared_type: Some("pdf".into()), provenance: "test".into(), meta, parent: None }
}

/// pdfium se inicializa una sola vez por proceso: todos los tests comparten la misma.
fn lib() -> &'static PdfiumLib {
    static LIB: OnceLock<PdfiumLib> = OnceLock::new();
    LIB.get_or_init(|| load_pdfium().expect("pdfium.dll no encontrada: correr vendor/fetch-pdfium.sh"))
}

/// Lo que devuelve el adaptador, separado en lo resuelto y lo que va a cuarentena.
fn adapt(a: &PdfAdapter, s: &Store, input: &BlobStored) -> (Vec<Adapted>, Vec<Unresolved>) {
    let bytes = s.get(&input.blob).unwrap();
    assert!(a.claims(&bytes));
    let (ok, err): (Vec<_>, Vec<_>) = a.adapt(input, &bytes, &Ctx::new(2, s)).into_iter().partition(Result::is_ok);
    (ok.into_iter().map(Result::unwrap).collect(), err.into_iter().map(|e| e.unwrap_err()).collect())
}

fn back(s: &Store, a: &Adapted) -> (Back, Option<Toc>) {
    let Adapted::Back { back, toc } = a else { panic!("esperaba un backend: {a:?}") };
    (s.get_json(back).unwrap(), toc.clone())
}

#[test]
fn revisions_signatures_and_garbage() {
    let lib = lib();
    let a = PdfAdapter::new(lib, None);
    let s = store("revisions");

    // 1. PDF firmado (actualización que no cambia páginas): solo sale el original derivado.
    let original = minimal_pdf("");
    let signed = ingest(&s, &append_update(original.clone()));
    let (out, err) = adapt(&a, &s, &signed);
    let [Adapted::Nested(derived)] = &out[..] else { panic!("esperaba solo el original derivado: {out:?}") };
    assert!(err.is_empty());
    assert_eq!(s.get(&derived.blob).unwrap(), original);
    assert_eq!(derived.parent, Some(signed.blob));
    assert_eq!(derived.meta, signed.meta, "la metadata opaca viaja sin tocarse");
    assert_eq!(s.lineage(&derived.blob).unwrap().derived_from, vec![signed.blob]);

    // 2. El original reinyectado ya no tiene revisiones: su backend, una superficie.
    let (out, _) = adapt(&a, &s, derived);
    let [b] = &out[..] else { panic!("{out:?}") };
    let (bk, toc) = back(&s, b);
    assert_eq!((bk.origin, bk.surfaces.len(), toc), (derived.blob, 1, None));

    // 3. Una actualización que agrega una página: siguen el original y el completo.
    let grown = ingest(&s, &append_page_update(minimal_pdf("")));
    let (out, _) = adapt(&a, &s, &grown);
    let [Adapted::Nested(_), b] = &out[..] else { panic!("{out:?}") };
    assert_eq!(back(&s, b).0.surfaces.len(), 2);

    // 4. Basura con encabezado de PDF: pdfium no la puede abrir.
    let junk = ingest(&s, b"%PDF-1.4\nesto no es un pdf");
    let (_, err) = adapt(&a, &s, &junk);
    assert!(matches!(&err[..], [u] if u.reason == Reason::BrokenXref), "{err:?}");

    // 5. Un PNG no es un PDF, diga lo que diga la extensión.
    assert!(!a.claims(b"\x89PNG\r\n\x1a\n...."));

    // 6. Un zip con un PDF guardado sin comprimir lleva `%PDF-` cerca del principio, pero es
    // un zip: lo abre el adaptador de zip y cada entrada vuelve al router.
    let mut zipped = b"PK\x03\x04".to_vec();
    zipped.extend([0u8; 26]);
    zipped.extend(b"balance.pdf");
    zipped.extend(minimal_pdf("x"));
    assert!(!a.claims(&zipped));
    // Basura que no es otro contenedor sigue siendo tolerada.
    let mut junk_first = b"\r\n\r\n".to_vec();
    junk_first.extend(minimal_pdf("x"));
    assert!(a.claims(&junk_first));
}

#[test]
fn one_surface_per_page_with_geometry_and_lineage() {
    let lib = lib();
    let s = store("minimal");
    let input = ingest(&s, &minimal_pdf(""));
    let (out, _) = adapt(&PdfAdapter::new(lib, None), &s, &input);
    let Adapted::Back { back: h, .. } = &out[0] else { panic!() };
    let bk: Back = s.get_json(h).unwrap();
    let [Surface::Drawn { geometry, passes }] = &bk.surfaces[..] else { panic!("{bk:?}") };
    // Página vacía y sin imágenes: no es un escaneo, no corre ninguna pasada.
    assert!(passes.is_empty());
    let g: SurfaceGeometry = s.get_json(geometry).unwrap();
    assert_eq!((g.width, g.height, g.glyphs.len()), (200.0, 200.0, 0));

    let raw = s.lineage(geometry).unwrap();
    assert_eq!(raw.derived_from, vec![input.blob]);
    assert!(raw.generated_by.starts_with("adapter-pdf@") && raw.generated_by.ends_with(&format!("+pdfium.{}", lib.version)), "{}", raw.generated_by);
    let l = s.lineage(h).unwrap();
    assert_eq!(l.derived_from, vec![input.blob, *geometry]);
    assert!(l.provenance.as_deref().unwrap().starts_with("PDF 1.7, 1 páginas, 0 revisiones, 0 firmas"), "{:?}", l.provenance);
}

#[test]
fn outlines_become_the_declared_toc() {
    let lib = lib();
    let s = store("outlines");
    let (out, _) = adapt(&PdfAdapter::new(lib, None), &s, &ingest(&s, &pdf_with_outlines()));
    let (bk, toc) = back(&s, &out[0]);
    assert_eq!(bk.surfaces.len(), 2);
    let got: Vec<(String, u8, Option<Region>)> = toc.unwrap().entries.into_iter().map(|e| (e.title, e.level, e.target)).collect();
    assert_eq!(
        got,
        [
            ("Estados contables".into(), 1, Some(Region::Surface { surface: 0, bbox: None })),
            ("Nota 1".into(), 2, Some(Region::Surface { surface: 1, bbox: None })),
        ]
    );
}

const POLLEDO: &str = "../../../cnv-etl/pdfs/30538748478/2026-06-30_a238f75b-8ae4-4c48-6cda-83adb6d1d515.pdf";

/// La página del spike, si el corpus de cnv-etl está al lado de este repo.
#[test]
fn polledo_balance_page_matches_spike() {
    let Ok(bytes) = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(POLLEDO)) else {
        eprintln!("corpus no disponible, se saltea");
        return;
    };
    let lib = lib();
    let s = store("polledo");
    let (out, err) = adapt(&PdfAdapter::new(lib, None), &s, &ingest(&s, &bytes));
    assert!(err.is_empty(), "{err:?}");
    let (bk, _) = back(&s, out.last().unwrap());
    assert_eq!(bk.surfaces.len(), 17);
    let Surface::Drawn { geometry, passes } = &bk.surfaces[3] else { panic!() };
    assert!(passes.is_empty());
    let g: SurfaceGeometry = s.get_json(geometry).unwrap();
    // Mismas cifras que el spike: 1.616 glifos reales (159 son espacios) en 321 objetos de texto.
    let m = measure(&g, &CollidedFonts::default()).to_map();
    assert_eq!((m["glyphs"], m["text_objects"]), (1457.0, 321.0));
    assert_eq!(g.glyphs.len(), 1616);
    assert!(g.glyphs.iter().any(|x| x.text == "7" && x.weight == Some(700)), "la nota 7 está en negrita");
    assert_eq!(g.strokes.iter().filter(|x| x.horizontal && x.filled).count(), 40);
}

/// El store por contenido supone que la misma entrada da los mismos bytes. Si algo no es
/// determinista (orden de un HashMap al serializar, paralelismo), esto lo detecta.
#[test]
fn same_pdf_gives_same_backend_in_independent_stores() {
    let lib = lib();
    let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(POLLEDO)).unwrap_or_else(|_| minimal_pdf(""));
    let run = |name: &str| -> Hash {
        let s = store(name);
        let (out, _) = adapt(&PdfAdapter::new(lib, None), &s, &ingest(&s, &bytes));
        match out.last().unwrap() {
            Adapted::Back { back, .. } => *back,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(run("det-a"), run("det-b"));
}

/// OCR real sobre un escaneo de una página del corpus. Se saltea si falta Tesseract o el corpus.
#[test]
fn tesseract_reads_a_scanned_page() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cnv-etl/pdfs/30709060836/2026-06-30_f00774e2-8cf7-41cd-a708-58064842a8cf.pdf");
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!("corpus no disponible, se saltea");
        return;
    };
    let cfg = match adapter_pdf::TesseractConfig::discover("spa") {
        Ok(c) => c,
        Err(e) => {
            eprintln!("se saltea: {e}");
            return;
        }
    };
    let lib = lib();
    let s = store("tesseract");
    let a = PdfAdapter::new(lib, Some(cfg));
    let input = ingest(&s, &bytes);
    let run = || {
        let (out, err) = adapt(&a, &s, &input);
        assert!(err.is_empty(), "{err:?}");
        back(&s, out.last().unwrap()).0
    };
    let bk = run();
    let Surface::Drawn { geometry, passes } = &bk.surfaces[0] else { panic!("{bk:?}") };
    assert!(passes[0].model.as_deref().unwrap().contains("spa.traineddata@"));
    let g: SurfaceGeometry = s.get_json(geometry).unwrap();
    let words: Vec<_> = g.glyphs.iter().filter(|x| x.confidence.is_some()).collect();
    assert!(words.len() > 30, "solo {} palabras", words.len());
    assert!(words.iter().all(|w| w.bbox.x1 <= g.width + 1.0 && w.bbox.y1 <= g.height + 1.0), "palabras fuera de la página");
    let mut conf: Vec<f32> = words.iter().map(|w| w.confidence.unwrap()).collect();
    conf.sort_by(f32::total_cmp);
    assert!(conf[conf.len() / 2] > 0.6, "mediana de confianza {}", conf[conf.len() / 2]);
    // Determinismo: otra corrida da el mismo backend.
    assert_eq!(run(), bk);
}

/// Una fuente cuyo `ToUnicode` manda dos códigos a cada letra: pdfium la lee como texto
/// válido ("abc…abc…"), y la medida la cuenta por lopdf.
#[test]
fn colliding_to_unicode_is_measured() {
    let pdf = pdf_with_to_unicode(COLLIDING_TO_UNICODE);
    let lib = lib();
    let s = store("collided");
    let (out, err) = adapt(&PdfAdapter::new(lib, None), &s, &ingest(&s, &pdf));
    assert!(err.is_empty(), "{err:?}");
    let (bk, _) = back(&s, out.last().unwrap());
    let Surface::Drawn { geometry, .. } = &bk.surfaces[0] else { panic!() };
    let g: SurfaceGeometry = s.get_json(geometry).unwrap();
    let text: String = g.glyphs.iter().map(|x| x.text.as_str()).collect();
    assert_eq!(text, "abcdefghijklmnopabcdefghijklmnop");
    let m = measure(&g, &CollidedFonts::from_maps(&font_maps(&pdf)));
    assert_eq!((m.glyphs, m.unmapped, m.collided), (32, 0, 32));
    assert!(m.patterns().is_empty(), "las colisiones todavía no activan un patrón");
}

/// Un vínculo `/URI` llega a la geometría en el espacio de visualización (y hacia abajo).
#[test]
fn uri_links_reach_the_geometry() {
    let pdf = adapter_pdf::fixtures::pdf_with_link("https://www.cnv.gov.ar");
    let lib = lib();
    let s = store("links");
    let (out, err) = adapt(&PdfAdapter::new(lib, None), &s, &ingest(&s, &pdf));
    assert!(err.is_empty(), "{err:?}");
    let (bk, _) = back(&s, out.last().unwrap());
    let Surface::Drawn { geometry, .. } = &bk.surfaces[0] else { panic!() };
    let g: SurfaceGeometry = s.get_json(geometry).unwrap();
    assert_eq!(g.links.len(), 1);
    assert_eq!((g.links[0].bbox.y0, g.links[0].bbox.y1, g.links[0].uri.as_str()), (90.0, 110.0, "https://www.cnv.gov.ar"));
}

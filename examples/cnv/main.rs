//! El flujo del corpus CNV escrito con la librería: lo que antes estaba cableado adentro del
//! engine (los umbrales calibrados con ese corpus, el léxico de balances, el arreglo de
//! importes leídos por OCR, qué hacer con un PDF firmado) vive acá, del lado de quien usa la
//! librería.
//!
//! ```text
//! cargo run --release --example cnv -- <salida> <pdf>...
//! ```
//!
//! Por cada PDF escribe `<salida>/<nombre>.txt` (el texto de cada hoja) y `<nombre>.json` (el
//! documento con la traza).

use instant_layer::helpers::{default_jobs, pdf_pages};
use instant_layer::ir::{Document, Failure, Normal, Outcome, Reason, Source, Step, Surface, VERSION};
use instant_layer::lexicon::Lexicon;
use instant_layer::pdf::{Doc, Pdfium, collided_glyphs, gid};
use instant_layer::signals::{self, Signals};
use instant_layer::tesseract::{self, Mode, Tesseract};
use instant_layer::{Kind, normalize, sniff};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Las 3000 palabras en más documentos de 40 carpetas del corpus.
const LEXICON: &str = include_str!("lexico.txt");

// Umbrales calibrados con el corpus CNV (ver docs/experimentos/disparo-ocr.md y
// texto-ilegible.md). Son de este corpus, no de la librería.

/// Menos glifos que esto: sin texto.
const MIN_TEXT: usize = 20;
/// Proporción cubierta por imágenes para considerar la hoja un escaneo.
const SCAN_COVER: f64 = 0.5;
/// Hoja sin texto con estos trazos: texto convertido en curvas.
const OUTLINED_STROKES: usize = 40;
/// Una hoja sin ningún glifo dispara con menos: un escaneo con márgenes o una portada en curvas.
const BLANK_SCAN_COVER: f64 = 0.25;
const BLANK_OUTLINED_STROKES: usize = 10;
/// Glifos sin Unicode útil a partir de los cuales la fuente no tiene mapeo.
const UNMAPPED_RATIO: f64 = 0.1;
/// Texto ilegible: con al menos 30 palabras de letras, menos del 10% en el léxico.
const LEXICAL_MIN_WORDS: usize = 30;
const LEXICAL_RATIO: f64 = 0.1;
/// La otra cara: una hoja de símbolos (`i&j`, `0c#q`).
const SYMBOL_MIN_WORDS: usize = 50;
const SYMBOL_RATIO: f64 = 0.5;
const SYMBOL_LETTER_RATIO: f64 = 0.1;

/// Qué hacer con una hoja.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Route {
    Native,
    /// Sin capa de texto: se suma lo leído.
    Ocr,
    /// El texto nativo es basura: se reemplaza.
    OcrReplace,
}

fn route(s: &Signals, lexicon: &Lexicon, g: &instant_layer::ir::Geometry) -> (Route, &'static str) {
    let scanned = s.image_cover > SCAN_COVER;
    let outlined = s.strokes >= OUTLINED_STROKES;
    let blank_with_ink = s.glyphs == 0 && (s.image_cover > BLANK_SCAN_COVER || s.strokes >= BLANK_OUTLINED_STROKES);
    if s.glyphs >= MIN_TEXT && s.unmapped_ratio() > UNMAPPED_RATIO {
        return (Route::OcrReplace, "unmapped_font");
    }
    // El léxico solo se mira si hay texto para juzgar.
    if s.glyphs >= LEXICAL_MIN_WORDS * 3 {
        let c = lexicon.coverage(&normalize::surface(g));
        let w = s.words as f64;
        let symbols = s.words >= SYMBOL_MIN_WORDS && s.symbol_words as f64 >= SYMBOL_RATIO * w && (s.letter_words as f64) < SYMBOL_LETTER_RATIO * w;
        if c.letter_words >= LEXICAL_MIN_WORDS && c.ratio() < LEXICAL_RATIO || symbols {
            return (Route::OcrReplace, "garbled_text");
        }
    }
    if s.glyphs < MIN_TEXT && (scanned || outlined) || blank_with_ink {
        return (Route::Ocr, "no_text_layer");
    }
    (Route::Native, "native")
}

/// Un importe leído por OCR con la puntuación del borde mal: Tesseract pierde el paréntesis de
/// cierre de los negativos (`(808.781.131`) y pega una comilla o barra de la celda
/// (`13.132.111.467|`). Los dígitos casi siempre están bien (docs/experimentos/ocr-importes.md):
/// se arregla solo la forma. Es una convención de balances, por eso está acá.
fn ocr_amount(text: &str) -> Option<String> {
    let t = text.trim_end_matches(['\'', '|', '`', '´', '’']);
    let body = t.trim_start_matches('(').trim_end_matches(')');
    let digits = body.chars().filter(char::is_ascii_digit).count();
    let shaped = digits >= 4 && body.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') && body.starts_with(|c: char| c.is_ascii_digit());
    shaped.then(|| if t.starts_with('(') && !t.ends_with(')') { format!("{t})") } else { t.to_string() })
}

fn fix_amounts(n: &mut Normal) {
    for w in n.lines.iter_mut().flat_map(|l| l.words.iter_mut()).filter(|w| w.source == Source::Ocr) {
        if let Some(t) = ocr_amount(&w.text) {
            w.text = t;
        }
    }
}

struct Flow<'a> {
    pdfium: &'a Pdfium,
    ocr: Option<Tesseract>,
    lexicon: Lexicon,
    jobs: usize,
}

impl Flow<'_> {
    /// Un PDF actualizado (firmado, casi siempre) se lee en su revisión original; el archivo
    /// completo solo si las actualizaciones cambiaron la cantidad de páginas.
    fn documents(&self, bytes: &[u8]) -> Vec<(String, Result<Document, Failure>)> {
        let full = Doc::open(self.pdfium, bytes);
        let original = full.as_ref().ok().and_then(|d| d.revisions().original(bytes));
        let mut out = Vec::new();
        if let (Ok(doc), Some(orig)) = (&full, original)
            && let Ok(o) = Doc::open(self.pdfium, orig)
        {
            let same = o.pages() == doc.pages();
            out.push(("original".to_string(), Ok(self.document(&o))));
            if same {
                return out;
            }
        }
        out.push(("completo".to_string(), full.map(|d| self.document(&d))));
        out
    }

    fn document(&self, doc: &Doc) -> Document {
        let surfaces = pdf_pages(doc, self.jobs, || (), |_, i, g| self.surface(doc, i, g));
        Document { version: VERSION, info: doc.info().clone(), surfaces }
    }

    fn surface(&self, doc: &Doc, i: u32, g: Result<instant_layer::ir::Geometry, Failure>) -> Surface {
        let mut trace = vec![Step::new(doc.engine())];
        let mut g = match g {
            Ok(g) => g,
            Err(f) => return Surface::missing(i, f, trace),
        };
        let repair = gid::repair_mac(&mut g, &self.lexicon);
        if repair.glyphs > 0 || !repair.rejected.is_empty() {
            trace.push(repair.step());
        }
        let s = signals::measure(&g);
        let (route, why) = route(&s, &self.lexicon, &g);
        let mut measures = s.to_map();
        // Medida, no ruta: las fuentes sintéticas de un OCR previo se dejan como están.
        measures.insert("collided_glyphs".into(), collided_glyphs(&g, doc.collided_fonts()) as f64);
        trace.push(Step::new("cnv").measures(measures).note(why));
        let mode = match route {
            Route::Native => return Surface::drawn(i, normalize::surface(&g), trace),
            Route::Ocr => Mode::Add,
            Route::OcrReplace => Mode::Replace,
        };
        let Some(ocr) = &self.ocr else {
            return Surface::missing(i, Failure::new(Reason::StrategyFailed, "la hoja pide OCR y no hay Tesseract"), trace);
        };
        match doc.render(i, ocr.dpi()).and_then(|img| ocr.read_oriented(&img).map_err(|e| Failure::new(Reason::StrategyFailed, e))) {
            Ok(r) => {
                trace.push(r.step(ocr));
                tesseract::apply(&mut g, r.words, mode);
                let mut n = normalize::surface(&g);
                fix_amounts(&mut n);
                Surface::drawn(i, n, trace)
            }
            Err(f) => Surface::missing(i, f, trace),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, pdfs @ ..] = &args[..] else {
        eprintln!("uso: cnv <salida> <pdf>...");
        std::process::exit(2);
    };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).expect("carpeta de salida");
    let pdfium = Pdfium::load().unwrap_or_else(|e| panic!("{e}"));
    let ocr = Tesseract::discover("spa").map_err(|e| eprintln!("aviso: sin OCR ({e})")).ok();
    let flow = Flow { pdfium: &pdfium, ocr, lexicon: Lexicon::from_lines(LEXICON), jobs: default_jobs() };
    for p in pdfs {
        let path = Path::new(p);
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{p}: {e}"));
        if sniff(&bytes) != Kind::Pdf {
            eprintln!("{p}: no es un PDF");
            continue;
        }
        let stem = path.file_stem().unwrap().to_string_lossy();
        for (which, doc) in flow.documents(&bytes) {
            let name = if which == "original" || which == "completo" && !out.join(format!("{stem}.txt")).exists() { stem.to_string() } else { format!("{stem}.{which}") };
            match doc {
                Ok(d) => {
                    let text: Vec<String> = d
                        .surfaces
                        .iter()
                        .map(|s| match &s.outcome {
                            Outcome::Drawn { normal } => normal.text(),
                            Outcome::Missing { reason, detail } => format!("[{reason:?}] {detail}"),
                        })
                        .collect();
                    std::fs::write(out.join(format!("{name}.txt")), text.join("\n")).unwrap();
                    std::fs::write(out.join(format!("{name}.json")), serde_json::to_string_pretty(&d).unwrap()).unwrap();
                    let routes: BTreeMap<String, usize> = d.surfaces.iter().flat_map(|s| s.trace.iter().filter(|t| t.by == "cnv")).fold(BTreeMap::new(), |mut m, t| {
                        *m.entry(t.note.clone()).or_default() += 1;
                        m
                    });
                    eprintln!("{p} ({which}): {} hojas {routes:?}", d.surfaces.len());
                }
                Err(f) => eprintln!("{p} ({which}): {f}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_amounts_get_their_edges_fixed() {
        assert_eq!(ocr_amount("(808.781.131").as_deref(), Some("(808.781.131)"));
        assert_eq!(ocr_amount("(52.380.464'").as_deref(), Some("(52.380.464)"));
        assert_eq!(ocr_amount("13.132.111.467|").as_deref(), Some("13.132.111.467"));
        assert_eq!(ocr_amount("(1.023.160)").as_deref(), Some("(1.023.160)"));
        for t in ["(Nota", "(12", "Junio'"] {
            assert_eq!(ocr_amount(t), None, "{t}");
        }
    }
}

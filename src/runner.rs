//! El flujo que aplica una política declarativa ([`crate::rules`]) a cada superficie de un PDF.
//! Lo comparten el binario (`run`, `explain`, `bench`, `serve`) y cualquiera que quiera la
//! política en JSON sin escribir su flujo.
//!
//! Además de la superficie, cada página deja un [`Record`]: las señales con las que se decidió
//! (el caché que usa el laboratorio de políticas para reevaluar sin volver a correr el OCR) y
//! medidas de calidad que el benchmark compara entre corridas. Los tiempos salen como
//! [`Event`](crate::events::Event)s.

use crate::events::{DOCUMENT, Sink, Stage, timed, timed_note};
use crate::helpers::par_map;
use crate::ir::{Document, Failure, Geometry, Normal, Reason, Source, Step, Surface, VERSION};
use crate::lexicon::Lexicon;
use crate::pdf::{Doc, Pdfium, collided_glyphs, gid};
use crate::rules::{Action, Policy};
use crate::tesseract::{self, Mode, Tesseract};
use crate::{normalize, signals};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Lo que hace falta para correr la política: pdfium, el OCR (si se encontró), la política y su
/// léxico.
pub struct Engine<'a> {
    pub pdfium: &'a Pdfium,
    pub ocr: Result<Tesseract, String>,
    pub policy: Policy,
    pub lexicon: Lexicon,
}

/// Lo que una página dejó para comparar y reevaluar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub doc: String,
    pub surface: u32,
    pub action: Action,
    /// La regla que se cumplió; vacío si ninguna, o el motivo si la página no se pudo leer.
    pub rule: String,
    /// `drawn` o el motivo por el que falta.
    pub outcome: String,
    /// Las señales con las que se decidió, antes de cualquier estrategia.
    pub signals: BTreeMap<String, f64>,
    pub quality: Quality,
}

/// Medidas de calidad de la superficie final. No dicen si el texto es correcto (para eso está el
/// conjunto sintético), pero sí en qué dirección cambió una página entre dos corridas.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    pub words: usize,
    /// Palabras que un léxico puede juzgar, y la proporción que conoce el de la política (0 sin
    /// léxico).
    pub letter_words: usize,
    pub lexicon_ratio: f64,
    /// Palabras con forma de importe (`1.234.567`, `(52.380)`).
    pub amounts: usize,
    pub ocr_words: usize,
    /// Confianza media de las palabras de OCR (1 si no hay).
    pub ocr_confidence: f64,
    /// Huella del texto: si cambia, la página cambió.
    pub text_hash: String,
}

impl Engine<'_> {
    /// La política y su léxico: la de `path`, o la genérica.
    pub fn load_policy(path: Option<&Path>) -> Result<(Policy, Lexicon), String> {
        let policy = match path {
            Some(p) => Policy::load(p)?,
            None => Policy::default(),
        };
        let lexicon = if policy.lexicon.as_os_str().is_empty() {
            Lexicon::default()
        } else {
            Lexicon::from_lines(&std::fs::read_to_string(&policy.lexicon).map_err(|e| format!("{}: {e}", policy.lexicon.display()))?)
        };
        Ok((policy, lexicon))
    }

    /// El documento entero: la geometría se saca en serie y cada página sigue en paralelo.
    pub fn document(&self, doc: &Doc, name: &str, jobs: usize, sink: &dyn Sink) -> (Document, Vec<Record>) {
        let pages: Vec<_> = (0..doc.pages()).map(|i| (i, timed(sink, name, i, Stage::Extract, || doc.geometry(i)))).collect();
        let out = par_map(jobs, pages, || (), |_, (i, g)| self.page(doc, name, i, g, sink));
        let (surfaces, records) = out.into_iter().unzip();
        (Document { version: VERSION, info: doc.info().clone(), surfaces }, records)
    }

    /// Una página: reparación (si la política la pide), señales, regla, estrategia,
    /// normalización.
    pub fn page(&self, doc: &Doc, name: &str, i: u32, g: Result<Geometry, Failure>, sink: &dyn Sink) -> (Surface, Record) {
        timed_note(sink, name, i, Stage::Surface, || self.page_inner(doc, name, i, g, sink), |(_, r)| if r.rule.is_empty() { format!("{:?}", r.action) } else { r.rule.clone() })
    }

    fn page_inner(&self, doc: &Doc, name: &str, i: u32, g: Result<Geometry, Failure>, sink: &dyn Sink) -> (Surface, Record) {
        let mut trace = vec![Step::new(doc.engine())];
        let mut record = Record { doc: name.to_string(), surface: i, action: Action::Keep, rule: String::new(), outcome: "drawn".into(), signals: BTreeMap::new(), quality: Quality::default() };
        let mut g = match g {
            Ok(g) => g,
            Err(f) => return self.missing(i, f, trace, record),
        };
        if self.policy.repair && !self.lexicon.is_empty() {
            let r = timed(sink, name, i, Stage::Repair, || gid::repair_mac(&mut g, &self.lexicon));
            if r.glyphs > 0 || !r.rejected.is_empty() {
                trace.push(r.step());
            }
        }
        // Una sola normalización para medir, juzgar con el léxico y, si la página queda como
        // está, para la salida.
        let normal = timed(sink, name, i, Stage::Normalize, || normalize::surface(&g));
        record.signals = timed(sink, name, i, Stage::Signals, || {
            let mut m = signals::measure_with(&g, &normal).to_map();
            m.insert("collided_glyphs".into(), collided_glyphs(&g, doc.collided_fonts()) as f64);
            if !self.lexicon.is_empty() {
                let c = self.lexicon.coverage(&normal);
                m.insert("lexicon_words".into(), c.letter_words as f64);
                m.insert("lexicon_ratio".into(), c.ratio());
            }
            m
        });
        let (action, step) = timed_note(sink, name, i, Stage::Decide, || self.policy.decide(&record.signals), |(a, _)| format!("{a:?}"));
        (record.action, record.rule) = self.policy.route(&record.signals);
        trace.push(step);
        let mode = match action {
            Action::Keep => return self.drawn(i, normal, trace, record),
            Action::Quarantine => return self.missing(i, Failure::new(Reason::Quarantined, "la política no confía en la superficie"), trace, record),
            Action::Ocr => Mode::Add,
            Action::OcrReplace => Mode::Replace,
        };
        let ocr = match &self.ocr {
            Ok(o) => o,
            Err(e) => return self.missing(i, Failure::new(Reason::StrategyFailed, format!("sin OCR: {e}")), trace, record),
        };
        let image = match timed(sink, name, i, Stage::Render, || doc.render(i, ocr.dpi())) {
            Ok(img) => img,
            Err(f) => return self.missing(i, f, trace, record),
        };
        match timed_note(sink, name, i, Stage::Ocr, || ocr.read_oriented(&image), |r| r.as_ref().map_or_else(|e| e.clone(), |r| format!("{} palabras, girada {}", r.words.len(), r.turned * 90))) {
            Ok(r) => {
                trace.push(r.step(ocr));
                tesseract::apply(&mut g, r.words, mode);
                let normal = timed(sink, name, i, Stage::Normalize, || normalize::surface(&g));
                self.drawn(i, normal, trace, record)
            }
            Err(e) => self.missing(i, Failure::new(Reason::StrategyFailed, e), trace, record),
        }
    }

    fn drawn(&self, i: u32, normal: Normal, trace: Vec<Step>, mut record: Record) -> (Surface, Record) {
        record.quality = quality(&normal, &self.lexicon);
        (Surface::drawn(i, normal, trace), record)
    }

    fn missing(&self, i: u32, f: Failure, trace: Vec<Step>, mut record: Record) -> (Surface, Record) {
        record.outcome = format!("{:?}", f.reason);
        if record.rule.is_empty() {
            record.rule = f.detail.clone();
        }
        (Surface::missing(i, f, trace), record)
    }
}

/// Abre el documento cronometrando.
pub fn open<'a>(pdfium: &'a Pdfium, bytes: &[u8], name: &str, sink: &dyn Sink) -> Result<Doc<'a>, Failure> {
    timed_note(sink, name, DOCUMENT, Stage::Open, || Doc::open(pdfium, bytes), |d| d.as_ref().map_or_else(|f| format!("{:?}", f.reason), |d| format!("{} páginas", d.pages())))
}

pub fn quality(n: &Normal, lexicon: &Lexicon) -> Quality {
    let words: Vec<_> = n.words().collect();
    let ocr: Vec<f32> = words.iter().filter(|w| w.source == Source::Ocr).map(|w| w.confidence).collect();
    let c = lexicon.coverage(n);
    Quality {
        words: words.len(),
        letter_words: c.letter_words,
        lexicon_ratio: c.ratio(),
        amounts: words.iter().filter(|w| is_amount(&w.text)).count(),
        ocr_words: ocr.len(),
        ocr_confidence: if ocr.is_empty() { 1.0 } else { ocr.iter().map(|&c| c as f64).sum::<f64>() / ocr.len() as f64 },
        text_hash: format!("{:016x}", fnv(n.text().as_bytes())),
    }
}

/// Un importe: dígitos con separadores de miles, al menos cuatro, con o sin paréntesis.
pub fn is_amount(w: &str) -> bool {
    let body = w.trim_start_matches(['(', '-', '$']).trim_end_matches([')', ',', ';', '.']);
    body.chars().filter(char::is_ascii_digit).count() >= 4 && body.contains(['.', ',']) && body.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') && body.starts_with(|c: char| c.is_ascii_digit())
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// Una página que cambiaría de ruta con otra política.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub doc: String,
    pub surface: u32,
    pub from: Action,
    pub to: Action,
    pub from_rule: String,
    pub to_rule: String,
}

/// El laboratorio de políticas: con las señales guardadas, qué páginas cambiarían de ruta con
/// `policy`. No corre ninguna estrategia: es instantáneo.
pub fn lab(policy: &Policy, records: &[Record]) -> Vec<Change> {
    records
        .iter()
        .filter(|r| !r.signals.is_empty())
        .filter_map(|r| {
            let (to, to_rule) = policy.route(&r.signals);
            (to != r.action || to_rule != r.rule).then(|| Change { doc: r.doc.clone(), surface: r.surface, from: r.action, to, from_rule: r.rule.clone(), to_rule })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_have_the_shape_of_a_balance_figure() {
        for a in ["1.234.567", "(52.380)", "13.132.111.467", "-1.000", "$1.250,50"] {
            assert!(is_amount(a), "{a}");
        }
        for a in ["2026", "12.3", "Nota", "1.2a3", "30-50001091-2"] {
            assert!(!is_amount(a), "{a}");
        }
    }

    #[test]
    fn the_lab_reports_only_pages_that_change_route() {
        let rec = |glyphs: f64, action, rule: &str| Record {
            doc: "a.pdf".into(),
            surface: 0,
            action,
            rule: rule.into(),
            outcome: "drawn".into(),
            signals: BTreeMap::from([("glyphs".to_string(), glyphs), ("image_cover".to_string(), 0.9)]),
            quality: Quality::default(),
        };
        let records = [rec(0.0, Action::Ocr, "escaneo"), rec(500.0, Action::Keep, "")];
        assert!(lab(&Policy::default(), &records).is_empty(), "la misma política no cambia nada");
        let stricter: Policy = serde_json::from_str(r#"{"rules": [{"name": "todo", "when": [["image_cover", ">", 0.5]], "then": "ocr_replace"}]}"#).unwrap();
        let changes = lab(&stricter, &records);
        assert_eq!(changes.len(), 2);
        assert_eq!((changes[1].from, changes[1].to), (Action::Keep, Action::OcrReplace));
    }
}

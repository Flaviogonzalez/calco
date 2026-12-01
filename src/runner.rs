use crate::Error;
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

/// Applies a policy to documents with pdfium, Tesseract and a lexicon.
pub struct Engine<'a> {
    /// The loaded pdfium library.
    pub pdfium: &'a Pdfium,
    /// The OCR engine, or why it is unavailable.
    pub ocr: Result<Tesseract, Error>,
    /// The policy to apply.
    pub policy: Policy,
    /// The policy's word list.
    pub lexicon: Lexicon,
}

/// A per-surface summary for benchmarks and the policy lab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Document name.
    pub doc: String,
    /// Surface index.
    pub surface: u32,
    /// Action taken.
    pub action: Action,
    /// Rule that chose it, or the failure detail.
    pub rule: String,
    /// `drawn`, or the failure reason.
    pub outcome: String,
    /// Signals measured.
    pub signals: BTreeMap<String, f64>,
    /// Quality of the resulting text.
    pub quality: Quality,
}

/// Quality measures of a surface's text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    /// Words.
    pub words: usize,
    /// Letter words.
    pub letter_words: usize,
    /// Lexicon coverage.
    pub lexicon_ratio: f64,
    /// Numeric tokens with grouping separators, such as `1,234.56`.
    pub amounts: usize,
    /// Words read by OCR.
    pub ocr_words: usize,
    /// Median OCR confidence.
    pub ocr_confidence: f64,
    /// Hash of the text, for detecting changes.
    pub text_hash: String,
}

impl Engine<'_> {
    /// Loads a policy and its lexicon, or the default policy.
    pub fn load_policy(path: Option<&Path>) -> Result<(Policy, Lexicon), Error> {
        let policy = match path {
            Some(p) => Policy::load(p)?,
            None => Policy::default(),
        };
        let lexicon = if policy.lexicon.as_os_str().is_empty() {
            Lexicon::default()
        } else {
            Lexicon::from_lines(&std::fs::read_to_string(&policy.lexicon).map_err(|e| Error::io(&policy.lexicon, e))?)
        };
        Ok((policy, lexicon))
    }

    /// Reads every surface of a document.
    pub fn document(&self, doc: &Doc, name: &str, jobs: usize, sink: &dyn Sink) -> (Document, Vec<Record>) {
        let pages: Vec<_> = (0..doc.pages()).map(|i| (i, timed(sink, name, i, Stage::Extract, || doc.geometry(i)))).collect();
        let out = par_map(jobs, pages, || (), |_, (i, g)| self.page(doc, name, i, g, sink));
        let (surfaces, records) = out.into_iter().unzip();
        (Document { version: VERSION, info: doc.info().clone(), surfaces }, records)
    }

    /// Reads one surface from its extracted geometry.
    pub fn page(&self, doc: &Doc, name: &str, i: u32, g: Result<Geometry, Failure>, sink: &dyn Sink) -> (Surface, Record) {
        timed_note(
            sink,
            name,
            i,
            Stage::Surface,
            || self.page_inner(doc, name, i, g, sink),
            |(_, r)| if r.rule.is_empty() { format!("{:?}", r.action) } else { r.rule.clone() },
        )
    }

    fn page_inner(&self, doc: &Doc, name: &str, i: u32, g: Result<Geometry, Failure>, sink: &dyn Sink) -> (Surface, Record) {
        let mut trace = vec![Step::new(doc.engine())];
        let mut record = Record {
            doc: name.to_string(),
            surface: i,
            action: Action::Keep,
            rule: String::new(),
            outcome: "drawn".into(),
            signals: BTreeMap::new(),
            quality: Quality::default(),
        };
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
            Action::Quarantine => {
                return self.missing(i, Failure::new(Reason::Quarantined, "the policy does not trust the surface"), trace, record);
            }
            Action::Ocr => Mode::Add,
            Action::OcrReplace => Mode::Replace,
        };
        let ocr = match &self.ocr {
            Ok(o) => o,
            Err(e) => return self.missing(i, Failure::new(Reason::StrategyFailed, format!("no OCR: {e}")), trace, record),
        };
        let image = match timed(sink, name, i, Stage::Render, || doc.render(i, ocr.dpi())) {
            Ok(img) => img,
            Err(f) => return self.missing(i, f, trace, record),
        };
        match timed_note(
            sink,
            name,
            i,
            Stage::Ocr,
            || ocr.read_oriented(&image),
            |r| r.as_ref().map_or_else(|e| e.to_string(), |r| format!("{} words, rotated {}", r.words.len(), r.turned * 90)),
        ) {
            Ok(r) => {
                trace.push(r.step(ocr));
                tesseract::apply(&mut g, r.words, mode);
                let normal = timed(sink, name, i, Stage::Normalize, || normalize::surface(&g));
                self.drawn(i, normal, trace, record)
            }
            Err(e) => self.missing(i, Failure::new(Reason::StrategyFailed, e.to_string()), trace, record),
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

/// Opens a document, emitting an `open` event.
pub fn open<'a>(pdfium: &'a Pdfium, bytes: &[u8], name: &str, sink: &dyn Sink) -> Result<Doc<'a>, Failure> {
    timed_note(
        sink,
        name,
        DOCUMENT,
        Stage::Open,
        || Doc::open(pdfium, bytes),
        |d| d.as_ref().map_or_else(|f| format!("{:?}", f.reason), |d| format!("{} pages", d.pages())),
    )
}

pub(crate) fn quality(n: &Normal, lexicon: &Lexicon) -> Quality {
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

/// Whether a token is a number with grouping separators, such as `1,234.56` or `(1.234)`.
pub fn is_amount(w: &str) -> bool {
    let body = w.trim_start_matches(['(', '-', '$']).trim_end_matches([')', ',', ';', '.']);
    body.chars().filter(char::is_ascii_digit).count() >= 4
        && body.contains(['.', ','])
        && body.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',')
        && body.starts_with(|c: char| c.is_ascii_digit())
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// A surface whose route would change under another policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// Document name.
    pub doc: String,
    /// Surface index.
    pub surface: u32,
    /// Action under the recorded policy.
    pub from: Action,
    /// Action under the new policy.
    pub to: Action,
    /// Rule under the recorded policy.
    pub from_rule: String,
    /// Rule under the new policy.
    pub to_rule: String,
}

/// Re-evaluates recorded signals under `policy`, without reading anything again.
pub fn lab(policy: &Policy, records: &[Record]) -> Vec<Change> {
    records
        .iter()
        .filter(|r| !r.signals.is_empty())
        .filter_map(|r| {
            let (to, to_rule) = policy.route(&r.signals);
            (to != r.action || to_rule != r.rule).then(|| Change {
                doc: r.doc.clone(),
                surface: r.surface,
                from: r.action,
                to,
                from_rule: r.rule.clone(),
                to_rule,
            })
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
        let records = [rec(0.0, Action::Ocr, "scan"), rec(500.0, Action::Keep, "")];
        assert!(lab(&Policy::default(), &records).is_empty(), "the same policy changes nothing");
        let stricter: Policy =
            serde_json::from_str(r#"{"rules": [{"name": "all", "when": [["image_cover", ">", 0.5]], "then": "ocr_replace"}]}"#).unwrap();
        let changes = lab(&stricter, &records);
        assert_eq!(changes.len(), 2);
        assert_eq!((changes[1].from, changes[1].to), (Action::Keep, Action::OcrReplace));
    }
}

use crate::Error;
use crate::ir::Step;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A declarative policy: an ordered list of rules over signals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Word list path, relative to the policy file.
    #[serde(default)]
    pub lexicon: PathBuf,
    /// Whether to try glyph-index repair before measuring.
    #[serde(default)]
    pub repair: bool,
    /// Tesseract language, such as `eng` or `spa`.
    #[serde(default = "default_ocr_lang")]
    pub ocr_lang: String,
    /// Rules in priority order: the first match wins.
    pub rules: Vec<Rule>,
}

/// A named condition set and the action it triggers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// Name recorded in the trace.
    pub name: String,
    /// Conditions that must all hold.
    pub when: Vec<Cond>,
    /// Action when they do.
    pub then: Action,
}

/// A comparison of a signal against a value: `["glyphs", ">=", 20]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cond(pub String, pub Op, pub f64);

/// Comparison operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    /// Less than.
    #[serde(rename = "<")]
    Lt,
    /// Less than or equal.
    #[serde(rename = "<=")]
    Le,
    /// Greater than.
    #[serde(rename = ">")]
    Gt,
    /// Greater than or equal.
    #[serde(rename = ">=")]
    Ge,
    /// Equal.
    #[serde(rename = "==")]
    Eq,
}

/// What to do with a surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Keep the native text layer.
    Keep,
    /// Run OCR and add its words to the native ones.
    Ocr,
    /// Run OCR and replace the native text.
    OcrReplace,
    /// Do not trust the surface: report it as missing.
    Quarantine,
}

fn default_ocr_lang() -> String {
    "eng".into()
}

impl Default for Policy {
    fn default() -> Self {
        let c = |s: &str, op, v| Cond(s.into(), op, v);
        Policy {
            lexicon: PathBuf::new(),
            repair: false,
            ocr_lang: default_ocr_lang(),
            rules: vec![
                Rule { name: "scan".into(), when: vec![c("glyphs", Op::Lt, 20.0), c("image_cover", Op::Gt, 0.5)], then: Action::Ocr },
                Rule {
                    name: "text_as_curves".into(),
                    when: vec![c("glyphs", Op::Lt, 20.0), c("strokes", Op::Ge, 40.0)],
                    then: Action::Ocr,
                },
                Rule {
                    name: "no_unicode".into(),
                    when: vec![c("glyphs", Op::Ge, 20.0), c("unmapped_ratio", Op::Gt, 0.1)],
                    then: Action::OcrReplace,
                },
            ],
        }
    }
}

impl Policy {
    /// Reads a policy from JSON, resolving the lexicon path next to it.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        let mut p: Policy = serde_json::from_str(&text).map_err(|e| Error::Invalid { path: path.into(), message: e.to_string() })?;
        if !p.lexicon.as_os_str().is_empty() && p.lexicon.is_relative() {
            p.lexicon = path.parent().unwrap_or(Path::new(".")).join(&p.lexicon);
        }
        Ok(p)
    }

    /// Picks the action for a surface and the trace step explaining it.
    pub fn decide(&self, signals: &BTreeMap<String, f64>) -> (Action, Step) {
        let hit = self.rule(signals);
        let (action, note) = match hit {
            Some(r) => (r.then, format!("{} → {:?}", r.name, r.then)),
            None => (Action::Keep, "no rule".to_string()),
        };
        (action, Step::new("policy").measures(signals.clone()).note(note))
    }
}

impl Policy {
    /// The first rule whose conditions hold.
    pub fn rule(&self, signals: &BTreeMap<String, f64>) -> Option<&Rule> {
        self.rules.iter().find(|r| r.when.iter().all(|Cond(s, op, v)| signals.get(s).is_some_and(|x| op.holds(*x, *v))))
    }

    /// The action and rule name for a set of signals.
    pub fn route(&self, signals: &BTreeMap<String, f64>) -> (Action, String) {
        self.rule(signals).map_or((Action::Keep, String::new()), |r| (r.then, r.name.clone()))
    }
}

impl Op {
    fn holds(self, x: f64, v: f64) -> bool {
        match self {
            Op::Lt => x < v,
            Op::Le => x <= v,
            Op::Gt => x > v,
            Op::Ge => x >= v,
            Op::Eq => x == v,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_rule_that_holds_wins() {
        let p: Policy = serde_json::from_str(
            r#"{"rules": [
            {"name": "scan", "when": [["glyphs", "<", 20], ["image_cover", ">", 0.5]], "then": "ocr"},
            {"name": "empty", "when": [["glyphs", "==", 0]], "then": "quarantine"}
        ]}"#,
        )
        .unwrap();
        let s = |g: f64, cover: f64| BTreeMap::from([("glyphs".to_string(), g), ("image_cover".to_string(), cover)]);
        assert_eq!(p.decide(&s(0.0, 0.9)).0, Action::Ocr);
        assert_eq!(p.decide(&s(0.0, 0.1)).0, Action::Quarantine);
        let (a, step) = p.decide(&s(500.0, 0.0));
        assert_eq!((a, step.note.as_str()), (Action::Keep, "no rule"));
        assert_eq!(step.measures["glyphs"], 500.0);
    }

    #[test]
    fn a_missing_signal_holds_nothing_and_unknown_fields_are_rejected() {
        let p = Policy::default();
        assert_eq!(p.decide(&BTreeMap::new()).0, Action::Keep);
        assert!(serde_json::from_str::<Policy>(r#"{"rules": [], "umbral": 3}"#).is_err());
        let round: Policy = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(round, p);
    }
}

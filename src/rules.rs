//! Política declarativa: reglas en JSON sobre las señales de cada superficie. Es una capa
//! opcional, para quien no quiere escribir el flujo en Rust (el binario `instant-layer` la usa).
//! Quien necesite algo que las reglas no expresan escribe su flujo con las herramientas, como
//! `examples/cnv`.
//!
//! ```json
//! {
//!   "lexicon": "lexico.txt",
//!   "repair": true,
//!   "rules": [
//!     { "name": "escaneo", "when": [["glyphs", "<", 20], ["image_cover", ">", 0.5]], "then": "ocr" },
//!     { "name": "sin unicode", "when": [["unmapped_ratio", ">", 0.1], ["glyphs", ">=", 20]], "then": "ocr_replace" }
//!   ]
//! }
//! ```
//!
//! Las condiciones de una regla se cumplen todas juntas; gana la primera regla que se cumple, y
//! si ninguna se cumple la superficie queda como está. Las señales son las de
//! [`crate::signals::Signals::to_map`], más `collided_glyphs` (glifos de fuentes con
//! `ToUnicode` colisionado) y, si hay léxico, `lexicon_words` y `lexicon_ratio`.

use crate::ir::Step;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Léxico del corpus, una palabra por línea; relativo al archivo de la política. Vacío: sin
    /// léxico (sin `lexicon_*` ni reparación de índices de glifo).
    #[serde(default)]
    pub lexicon: PathBuf,
    /// Intentar decodificar fuentes con índices de glifo en orden Mac, aceptando solo si el
    /// resultado se lee según el léxico.
    #[serde(default)]
    pub repair: bool,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub when: Vec<Cond>,
    pub then: Action,
}

/// `["glyphs", "<", 20]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cond(pub String, pub Op, pub f64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
    #[serde(rename = "==")]
    Eq,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Dejar la superficie como está.
    Keep,
    /// Leerla con OCR y sumar lo leído al texto nativo.
    Ocr,
    /// Leerla con OCR y reemplazar el texto nativo.
    OcrReplace,
    /// No confiar en ella.
    Quarantine,
}

impl Default for Policy {
    /// Una política genérica, sin nada de un corpus: OCR a lo que no tiene capa de texto y
    /// reemplazo del texto sin Unicode útil.
    fn default() -> Self {
        let c = |s: &str, op, v| Cond(s.into(), op, v);
        Policy {
            lexicon: PathBuf::new(),
            repair: false,
            rules: vec![
                Rule { name: "escaneo".into(), when: vec![c("glyphs", Op::Lt, 20.0), c("image_cover", Op::Gt, 0.5)], then: Action::Ocr },
                Rule { name: "texto en curvas".into(), when: vec![c("glyphs", Op::Lt, 20.0), c("strokes", Op::Ge, 40.0)], then: Action::Ocr },
                Rule { name: "sin unicode".into(), when: vec![c("glyphs", Op::Ge, 20.0), c("unmapped_ratio", Op::Gt, 0.1)], then: Action::OcrReplace },
            ],
        }
    }
}

impl Policy {
    /// Lee la política de un archivo JSON. El léxico queda con la ruta resuelta.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut p: Policy = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if !p.lexicon.as_os_str().is_empty() && p.lexicon.is_relative() {
            p.lexicon = path.parent().unwrap_or(Path::new(".")).join(&p.lexicon);
        }
        Ok(p)
    }

    /// La acción de la primera regla que se cumple y el paso de la traza con las señales que
    /// se miraron. Una señal que no está no cumple ninguna condición.
    pub fn decide(&self, signals: &BTreeMap<String, f64>) -> (Action, Step) {
        let hit = self.rule(signals);
        let (action, note) = match hit {
            Some(r) => (r.then, format!("{} → {:?}", r.name, r.then)),
            None => (Action::Keep, "ninguna regla".to_string()),
        };
        (action, Step::new("policy").measures(signals.clone()).note(note))
    }
}

impl Policy {
    /// La primera regla que se cumple, si alguna.
    pub fn rule(&self, signals: &BTreeMap<String, f64>) -> Option<&Rule> {
        self.rules.iter().find(|r| r.when.iter().all(|Cond(s, op, v)| signals.get(s).is_some_and(|x| op.holds(*x, *v))))
    }

    /// La acción y el nombre de la regla (vacío si ninguna se cumple).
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
        let p: Policy = serde_json::from_str(r#"{"rules": [
            {"name": "escaneo", "when": [["glyphs", "<", 20], ["image_cover", ">", 0.5]], "then": "ocr"},
            {"name": "vacía", "when": [["glyphs", "==", 0]], "then": "quarantine"}
        ]}"#)
        .unwrap();
        let s = |g: f64, cover: f64| BTreeMap::from([("glyphs".to_string(), g), ("image_cover".to_string(), cover)]);
        assert_eq!(p.decide(&s(0.0, 0.9)).0, Action::Ocr);
        assert_eq!(p.decide(&s(0.0, 0.1)).0, Action::Quarantine);
        let (a, step) = p.decide(&s(500.0, 0.0));
        assert_eq!((a, step.note.as_str()), (Action::Keep, "ninguna regla"));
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

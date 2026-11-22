//! El documento que arma un flujo: sus propiedades declaradas y, por cada superficie, el
//! resultado y la traza de cómo se llegó a él.
//!
//! La librería no arma documentos sola: da las piezas ([`Surface`], [`Step`]) para que el flujo
//! deje escrito qué midió, qué decidió y qué corrió en cada superficie. Esa traza es la
//! herramienta de depuración: "página 4, `control_ratio` = 0,05, regla 3 → nativo".

use crate::ir::Normal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// v2: crate único; glifos y palabras con procedencia y confianza siempre presentes; traza por
/// superficie; sin store ni hashes.
pub const VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Document {
    pub version: u32,
    pub info: Info,
    /// En el orden del documento, una por superficie (hoja).
    pub surfaces: Vec<Surface>,
}

/// Propiedades que el archivo declara de sí mismo, tal como vienen; cadena vacía si no está.
/// Quien las consuma decide si le sirven: un título como "Microsoft Word - balance.docx" no
/// es un título.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Info {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
    /// ISO 8601 (`2026-08-31`) si se pudo leer; si no, tal como viene.
    pub created: String,
    /// Las herramientas que produjeron el archivo, de la más vieja a la más nueva (historial
    /// XMP, Creator, Producer). Es una etiqueta para agrupar, no para decidir.
    pub producers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Surface {
    pub index: u32,
    pub outcome: Outcome,
    /// Lo que pasó, en orden: medidas, decisiones y estrategias.
    pub trace: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Drawn { normal: Normal },
    /// No se pudo dibujar, o el flujo decidió no confiar en ella.
    Missing { reason: Reason, detail: String },
}

/// Un paso de la traza. Todos tienen la misma forma: quién (con versión o modelo), si aceptó
/// su resultado, qué midió y una nota legible.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Step {
    /// `signals`, `policy`, `gid-mac`, `tesseract 5.4.0 spa.traineddata@…`, etc.
    pub by: String,
    pub accepted: bool,
    pub measures: BTreeMap<String, f64>,
    pub note: String,
}

impl Step {
    pub fn new(by: impl Into<String>) -> Self {
        Step { by: by.into(), accepted: true, ..Step::default() }
    }

    pub fn accepted(mut self, accepted: bool) -> Self {
        self.accepted = accepted;
        self
    }

    pub fn measures(mut self, measures: BTreeMap<String, f64>) -> Self {
        self.measures = measures;
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }
}

/// Motivos tipados de por qué algo no se pudo leer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Ningún formato conocido.
    Unrecognized,
    /// Formato reconocido que la librería no lee (un `docx` empaquetado como zip).
    Unsupported,
    /// El archivo está roto (tabla de referencias, estructura).
    BrokenFile,
    Encrypted,
    PageCorrupt,
    /// Una estrategia falló al correr (el OCR no respondió).
    StrategyFailed,
    /// El flujo decidió no confiar en la superficie.
    Quarantined,
}

/// Algo que no se pudo leer, con su motivo y el detalle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Failure {
    pub reason: Reason,
    pub detail: String,
}

impl Failure {
    pub fn new(reason: Reason, detail: impl Into<String>) -> Self {
        Failure { reason, detail: detail.into() }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.reason, self.detail)
    }
}

impl std::error::Error for Failure {}

impl Surface {
    pub fn drawn(index: u32, normal: Normal, trace: Vec<Step>) -> Self {
        Surface { index, outcome: Outcome::Drawn { normal }, trace }
    }

    pub fn missing(index: u32, failure: Failure, trace: Vec<Step>) -> Self {
        Surface { index, outcome: Outcome::Missing { reason: failure.reason, detail: failure.detail }, trace }
    }
}

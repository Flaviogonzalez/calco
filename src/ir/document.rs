use crate::ir::Normal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Current contract version.
pub const VERSION: u32 = 2;

/// A read document: declared metadata plus one surface per sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Document {
    /// Contract version, [`VERSION`] when produced.
    pub version: u32,
    /// What the file declares about itself.
    pub info: Info,
    /// In document order, one per surface (sheet).
    pub surfaces: Vec<Surface>,
}

/// Properties the file declares about itself, verbatim; empty string when absent.
/// Consumers decide whether to trust them: a title like "Microsoft Word - balance.docx" is not a title.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Info {
    /// Declared title.
    pub title: String,
    /// Declared author.
    pub author: String,
    /// Declared subject.
    pub subject: String,
    /// Declared keywords.
    pub keywords: String,
    /// ISO 8601 (`2026-08-31`) when parseable; otherwise verbatim.
    pub created: String,
    /// Tools that produced the file, oldest first (XMP history, Creator, Producer).
    /// A label for grouping, not for deciding.
    pub producers: Vec<String>,
}

/// One sheet: its outcome and the trace that led to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Surface {
    /// Zero-based position in the document.
    pub index: u32,
    /// Whether the surface was drawn, and its content.
    pub outcome: Outcome,
    /// What happened, in order: measurements, decisions and strategies.
    pub trace: Vec<Step>,
}

/// What came out of reading a surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    /// Read and normalized.
    Drawn {
        /// The normalized content.
        normal: Normal,
    },
    /// Could not be drawn, or the pipeline chose not to trust it.
    Missing {
        /// Why it is missing.
        reason: Reason,
        /// Details for humans.
        detail: String,
    },
}

/// One trace step. All share the same shape: who (with version or model), whether its result
/// was accepted, what it measured, and a readable note.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Step {
    /// Who produced the step, with version or model.
    pub by: String,
    /// Whether its result was accepted.
    pub accepted: bool,
    /// What it measured.
    pub measures: BTreeMap<String, f64>,
    /// A readable note.
    pub note: String,
}

impl Step {
    /// Starts a step attributed to `by`.
    pub fn new(by: impl Into<String>) -> Self {
        Step { by: by.into(), accepted: true, ..Step::default() }
    }

    /// Sets whether the step's result was accepted.
    pub fn accepted(mut self, accepted: bool) -> Self {
        self.accepted = accepted;
        self
    }

    /// Sets the step's measurements.
    pub fn measures(mut self, measures: BTreeMap<String, f64>) -> Self {
        self.measures = measures;
        self
    }

    /// Sets the step's note.
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }
}

/// Typed reasons why something could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// No known format.
    Unrecognized,
    /// Recognized format the library does not read (a `docx` packaged as zip).
    Unsupported,
    /// The file is broken (xref table, structure).
    BrokenFile,
    /// The file is encrypted.
    Encrypted,
    /// A page could not be extracted or rendered.
    PageCorrupt,
    /// A strategy failed to run (OCR did not respond).
    StrategyFailed,
    /// The pipeline chose not to trust the surface.
    Quarantined,
}

/// Something that could not be read, with its reason and detail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Failure {
    /// Why it failed.
    pub reason: Reason,
    /// Details for humans.
    pub detail: String,
}

impl Failure {
    /// Creates a failure.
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
    /// A drawn surface.
    pub fn drawn(index: u32, normal: Normal, trace: Vec<Step>) -> Self {
        Surface { index, outcome: Outcome::Drawn { normal }, trace }
    }

    /// A surface that could not be read.
    pub fn missing(index: u32, failure: Failure, trace: Vec<Step>) -> Self {
        Surface { index, outcome: Outcome::Missing { reason: failure.reason, detail: failure.detail }, trace }
    }
}

//! Lo que circula entre el host y los adaptadores. Los blobs viajan por hash (el contenido
//! vive en el store). Ningún mensaje es de una página: la página es una unidad de trabajo
//! adentro de un adaptador, no del contrato.

use crate::Hash;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Metadata de la fuente. Viaja adjunta al blob y ningún nodo del engine la lee.
pub type OpaqueMeta = BTreeMap<String, serde_json::Value>;

/// `blob.stored`: 1 blob.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlobStored {
    pub blob: Hash,
    pub size: u64,
    pub declared_type: Option<String>,
    /// De dónde salió: ruta local, URL, o el nombre de la etapa si es derivado.
    pub provenance: String,
    pub meta: OpaqueMeta,
    /// Blob del que se derivó (zip desempaquetado, revisión cortada).
    pub parent: Option<Hash>,
}

/// `back.ready`: 1 documento normalizado. El `Normalized` está en el store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BackReady {
    /// El blob del que salió.
    pub origin: Hash,
    /// El `Back` crudo (la geometría tal como la dio el adaptador).
    pub back: Hash,
    /// El `Normalized`: palabras y líneas por superficie.
    pub normalized: Hash,
    pub surfaces: u32,
    /// Superficies que no se pudieron dibujar.
    pub missing: u32,
}

/// Motivos tipados de cuarentena.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Ningún adaptador reconoce el formato.
    Unrecognized,
    /// Formato reconocido que el engine no procesa (por ejemplo `docx` subido como PDF).
    UnsupportedFormat(String),
    BrokenXref,
    EncryptedWithoutKey,
    PageCorrupt,
    NoTextLayer,
    UnrecoverableUnicode,
    PatternWithoutPass,
    PassDidNotConverge,
    Other(String),
}

/// `*.unresolved`: 1 caso que va a cuarentena.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Unresolved {
    pub stage: String,
    pub input: Hash,
    /// La superficie del documento, si el caso es de una sola: el documento la conserva como
    /// un bloque `gap`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<u32>,
    pub reason: Reason,
    pub detail: String,
}

impl Unresolved {
    pub fn new(stage: &str, input: Hash, reason: Reason, detail: impl Into<String>) -> Self {
        Unresolved { stage: stage.to_string(), input, surface: None, reason, detail: detail.into() }
    }

    pub fn on_surface(mut self, surface: u32) -> Self {
        self.surface = Some(surface);
        self
    }
}

/// Cómo se generó una entidad del store: `prov:wasGeneratedBy` + `prov:wasDerivedFrom`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Lineage {
    pub entity: Hash,
    /// Etapa o adaptador que lo produjo, con versión (`adapter-zip@0.1.0`, `ingest-file`).
    pub generated_by: String,
    pub derived_from: Vec<Hash>,
    /// Ruta, URL o cualquier otra procedencia legible.
    pub provenance: Option<String>,
}

/// Lo que entrega un adaptador por un blob.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Adapted {
    /// Un blob que estaba adentro (la entrada de un zip, la revisión original de un PDF), que
    /// el adaptador ya guardó: vuelve a entrar por el router.
    Nested(BlobStored),
    /// El backend: un `Back` que el adaptador guardó, con su linaje. Lo normaliza el host.
    Back { back: Hash },
}

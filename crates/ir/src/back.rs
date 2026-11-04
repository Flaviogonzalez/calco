//! Backend: el nivel bajo de un documento, la geometría de cada una de sus superficies.
//!
//! Una superficie es un plano de coordenadas (una hoja de PDF, una diapositiva, una imagen),
//! no una unidad de trabajo ni de estructura: el backend es del documento entero y viaja
//! como una lista de hashes. La geometría de cada superficie vive en el store.

use crate::{Hash, Reason};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Back {
    pub ir_version: u32,
    /// El blob del que salió.
    pub origin: Hash,
    /// En el orden del documento. Una región `surface: i` del frontend apunta a `surfaces[i]`.
    pub surfaces: Vec<Surface>,
    /// Lo que el archivo declara de sí mismo (el diccionario `Info` de un PDF).
    #[serde(default)]
    pub info: Info,
}

/// Propiedades declaradas del archivo, tal como vienen. Quien arma el frontend decide si le
/// sirven: un título como "Microsoft Word - balance.docx" no es un título.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Info {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keywords: Option<String>,
    /// ISO 8601 si se pudo leer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
}

/// Una pasada de normalización que corrió sobre la geometría, con el modelo si usó uno.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PassRun {
    pub pass: String,
    pub version: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Surface {
    /// `geometry` es un `SurfaceGeometry` en el store, después de las pasadas.
    Drawn {
        geometry: Hash,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        passes: Vec<PassRun>,
    },
    /// No se pudo dibujar: el reconstructor deja un `Gap` en su lugar.
    Missing { reason: Reason },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_round_trips_with_a_missing_surface() {
        let b = Back {
            ir_version: crate::IR_VERSION,
            origin: Hash::of(b"pdf"),
            surfaces: vec![
                Surface::Drawn { geometry: Hash::of(b"g0"), passes: vec![] },
                Surface::Drawn { geometry: Hash::of(b"g1"), passes: vec![PassRun { pass: "ocr".into(), version: "0.1.0".into(), model: Some("spa".into()) }] },
                Surface::Missing { reason: Reason::Other("unmapped_font".into()) },
            ],
            info: Info::default(),
        };
        let json = serde_json::to_string(&b).unwrap();
        assert!(json.contains(r#"{"kind":"missing","reason":{"other":"unmapped_font"}}"#), "{json}");
        assert_eq!(serde_json::from_str::<Back>(&json).unwrap(), b);
    }
}

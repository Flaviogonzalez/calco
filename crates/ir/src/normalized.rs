//! Backend normalizado: la salida del engine. Los glifos legibles de cada superficie,
//! agrupados en palabras y líneas, con el formato resuelto por palabra (familia sin prefijos
//! de subconjunto, negrita por el nombre de la fuente, color sin alfa).
//!
//! Lo que se descarta al normalizar: el texto invisible que no está sobre una imagen (capas
//! de OCR huérfanas), los glifos vacíos y las barras verticales que Tesseract lee de los
//! bordes de una tabla. Lo que no se interpreta: bloques, tablas, títulos. Eso es de quien
//! consuma esta salida.
//!
//! **Marco de lectura.** Cada línea lleva el ángulo de su texto. Para `angle` 0 las
//! coordenadas son las de la superficie; para otro ángulo son las del marco girado en el que
//! el texto queda horizontal (así se comparan huecos y baselines igual que en el texto
//! normal).

use crate::{BBox, Fill, Hash, ImageBox, LinkBox, Reason, Stroke};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// v1: palabras y líneas con formato por palabra.
pub const NORMAL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Normalized {
    pub normal_version: u32,
    /// El blob del que salió.
    pub origin: Hash,
    /// El `Back` crudo que se normalizó.
    pub back: Hash,
    /// En el orden del documento, una por superficie del `Back`.
    pub surfaces: Vec<NormalRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NormalRef {
    /// `normal` es un `NormalSurface` en el store.
    Drawn { normal: Hash },
    Missing { reason: Reason },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NormalSurface {
    pub normal_version: u32,
    pub width: f32,
    pub height: f32,
    /// De arriba hacia abajo dentro de cada ángulo; los ángulos, de menor a mayor.
    pub lines: Vec<NormalLine>,
    pub strokes: Vec<Stroke>,
    pub fills: Vec<Fill>,
    pub images: Vec<ImageBox>,
    pub links: Vec<LinkBox>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NormalLine {
    /// Grados en sentido horario, como en `Glyph::angle`: 0, 90, 180 o 270 en la práctica.
    pub angle: f32,
    pub baseline: f32,
    pub bbox: BBox,
    /// De izquierda a derecha en el marco de lectura.
    pub words: Vec<NormalWord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NormalWord {
    pub text: String,
    pub bbox: BBox,
    /// El tamaño dominante de sus glifos, en puntos.
    pub size: f32,
    /// La familia: `ABCDEF+TimesNewRomanPS-BoldMT` → `TimesNewRoman`.
    pub font: String,
    pub bold: bool,
    pub italic: bool,
    /// `[r, g, b]`; negro si el PDF no lo dice.
    pub color: [u8; 3],
    /// La produjo un modelo (OCR), no la capa de texto del archivo.
    pub ocr: bool,
    /// En [0, 1]; 1 para el texto nativo.
    pub confidence: f32,
}

impl NormalSurface {
    /// El texto de la superficie, una línea por renglón y las palabras separadas por un espacio.
    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
    }
}

//! Superficie normalizada: los glifos legibles agrupados en palabras y líneas, con el formato
//! resuelto por palabra (familia sin prefijos de subconjunto, color sin alfa) y de dónde salió
//! cada palabra.
//!
//! No interpreta: no hay bloques, tablas ni títulos. Eso es de quien consuma esta salida.
//!
//! **Marco de lectura.** Cada línea lleva el ángulo de su texto. Para `angle` 0 las
//! coordenadas son las de la superficie; para otro ángulo son las del marco girado en el que
//! el texto queda horizontal (así se comparan huecos y baselines igual que en el texto
//! normal).

use crate::ir::{BBox, Fill, ImageBox, LinkBox, Source, Stroke};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Normal {
    pub width: f32,
    pub height: f32,
    /// De arriba hacia abajo dentro de cada ángulo; los ángulos, de menor a mayor.
    pub lines: Vec<Line>,
    pub strokes: Vec<Stroke>,
    pub fills: Vec<Fill>,
    pub images: Vec<ImageBox>,
    pub links: Vec<LinkBox>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Line {
    /// Grados en sentido horario, como en `Glyph::angle`: 0, 90, 180 o 270 en la práctica.
    pub angle: f32,
    pub baseline: f32,
    pub bbox: BBox,
    /// De izquierda a derecha en el marco de lectura.
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Word {
    pub text: String,
    pub bbox: BBox,
    /// El tamaño dominante de sus glifos, en puntos.
    pub size: f32,
    /// La familia: `ABCDEF+TimesNewRomanPS-BoldMT` → `TimesNewRoman`.
    pub font: String,
    pub bold: bool,
    pub italic: bool,
    /// `[r, g, b]`.
    pub color: [u8; 3],
    /// La procedencia menos confiable de sus glifos: OCR antes que reparado, reparado antes
    /// que nativo.
    pub source: Source,
    /// La menor de sus glifos, en [0, 1].
    pub confidence: f32,
}

impl Line {
    /// Una caja de esta línea (la suya o la de una de sus palabras) llevada del marco de lectura
    /// a la superficie, para dibujarla o compararla con la página. Con `angle` 0 es la misma.
    pub fn on_surface(&self, b: &BBox) -> BBox {
        if self.angle == 0.0 {
            return *b;
        }
        let (s, c) = self.angle.to_radians().sin_cos();
        let rot = |(x, y): (f32, f32)| (x * c - y * s, x * s + y * c);
        let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)].map(rot);
        let (xs, ys) = (corners.map(|p| p.0), corners.map(|p| p.1));
        let min = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
        let max = |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max);
        BBox { x0: min(xs), y0: min(ys), x1: max(xs), y1: max(ys) }
    }
}

impl Normal {
    /// El texto de la superficie, una línea por renglón y las palabras separadas por un espacio.
    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
    }

    pub fn words(&self) -> impl Iterator<Item = &Word> {
        self.lines.iter().flat_map(|l| &l.words)
    }
}

//! IR geométrica de una superficie (una hoja de PDF, una imagen): lo que se dibuja, sin
//! interpretar.
//!
//! **Espacio de coordenadas.** Puntos PDF (1/72") en el espacio de *visualización*: la página
//! tal como se ve, después de aplicar `/Rotate` y con el origen en la esquina superior
//! izquierda de la CropBox (o de la MediaBox si no hay CropBox); `y` crece hacia abajo.
//! `width` y `height` son el tamaño visible. Un contenido fuera de la caja visible conserva
//! sus coordenadas, que pueden quedar negativas o pasar del borde.
//!
//! **Evolución.** Agregar un campo con valor por defecto no rompe a nadie; cambiar el
//! significado de uno sí, y obliga a subir `IR_VERSION`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// v1: espacio de visualización (rotación y cajas desplazadas), ángulo de glifos, rellenos.
pub const IR_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl BBox {
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn area(&self) -> f32 {
        self.width() * self.height()
    }

    pub fn union(self, o: BBox) -> BBox {
        BBox { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    Fill,
    Stroke,
    FillStroke,
    /// Modo 3: típico del OCR previo superpuesto a un escaneo.
    Invisible,
    Clip,
}

/// Color RGBA de 8 bits por canal.
pub type Rgba = [u8; 4];

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Glyph {
    pub text: String,
    pub bbox: BBox,
    /// Origen sobre la baseline.
    pub origin: (f32, f32),
    pub size: f32,
    pub font: String,
    pub weight: Option<u16>,
    pub italic: bool,
    /// Grados en sentido horario respecto de la horizontal de lectura, en [0, 360).
    /// 0 es texto normal; 90, texto que baja; 270, texto que sube (sellos, márgenes).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: f32,
    pub render_mode: RenderMode,
    pub color: Option<Rgba>,
    /// Índice del objeto de texto (≈ operador `Tj`/`TJ`) que lo dibuja.
    pub object: Option<u32>,
    /// Confianza en [0, 1] cuando el glifo lo produjo un modelo (OCR); `None` si viene del PDF.
    pub confidence: Option<f32>,
}

/// Trazo o rectángulo fino: rayas de totales, bordes de celda.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stroke {
    pub bbox: BBox,
    pub horizontal: bool,
    /// Word dibuja los bordes como rectángulos rellenos; otros generadores los trazan.
    pub filled: bool,
    #[serde(default)]
    pub color: Option<Rgba>,
}

/// Rectángulo relleno que no es fino: sombreado de filas, recuadros, máscaras blancas que
/// tapan contenido. Los que cubren casi toda la página (fondos) no se incluyen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fill {
    pub bbox: BBox,
    pub color: Option<Rgba>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImageBox {
    pub bbox: BBox,
    /// La imagen en el store (PNG), si se extrajo. Los escaneos de página entera no se
    /// guardan: ya son la superficie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<crate::Hash>,
}

/// Una zona que lleva a una URL (una anotación de vínculo).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LinkBox {
    pub bbox: BBox,
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SurfaceGeometry {
    pub ir_version: u32,
    pub width: f32,
    pub height: f32,
    /// `/Rotate` que se aplicó para llegar al espacio de visualización (0, 90, 180, 270).
    #[serde(default)]
    pub rotation: u16,
    /// Objetos de texto de la página (≈ operadores `Tj`/`TJ`), dibujen o no algún glifo.
    pub text_objects: u32,
    pub glyphs: Vec<Glyph>,
    pub strokes: Vec<Stroke>,
    #[serde(default)]
    pub fills: Vec<Fill>,
    pub images: Vec<ImageBox>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkBox>,
}

impl SurfaceGeometry {
    pub fn new(width: f32, height: f32) -> Self {
        SurfaceGeometry {
            ir_version: IR_VERSION,
            width,
            height,
            rotation: 0,
            text_objects: 0,
            glyphs: vec![],
            strokes: vec![],
            fills: vec![],
            images: vec![],
            links: vec![],
        }
    }
}

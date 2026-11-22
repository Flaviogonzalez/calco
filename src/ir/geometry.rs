//! Geometría de una superficie (una hoja de PDF, una imagen): lo que se dibuja, sin
//! interpretar.
//!
//! **Espacio de coordenadas.** Puntos PDF (1/72") en el espacio de *visualización*: la página
//! tal como se ve, después de aplicar `/Rotate` y con el origen en la esquina superior
//! izquierda de la CropBox (o de la MediaBox si no hay CropBox); `y` crece hacia abajo.
//! `width` y `height` son el tamaño visible. Un contenido fuera de la caja visible conserva
//! sus coordenadas, que pueden quedar negativas o pasar del borde.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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

/// El color que se usa cuando el archivo no declara uno: negro opaco, que es como se dibuja.
pub const BLACK: Rgba = [0, 0, 0, 255];

/// De dónde salió el texto de un glifo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// La capa de texto del archivo, tal como la entrega.
    Native,
    /// La capa de texto del archivo, corregida por una estrategia (por ejemplo, índices de
    /// glifo decodificados). La traza dice cuál.
    Repaired,
    /// Lo leyó un modelo (OCR).
    Ocr,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Glyph {
    /// Un carácter para el texto nativo; la palabra entera para el OCR, que no sabe dónde
    /// empieza cada letra.
    pub text: String,
    pub bbox: BBox,
    /// Origen sobre la baseline.
    pub origin: (f32, f32),
    pub size: f32,
    /// El nombre de la fuente como lo da el archivo; `ocr` para el OCR.
    pub font: String,
    /// Lo resuelve quien extrae, con lo que sabe del formato (para un PDF, el nombre de la
    /// fuente manda sobre el peso declarado).
    pub bold: bool,
    pub italic: bool,
    /// Grados en sentido horario respecto de la horizontal de lectura, en [0, 360).
    /// 0 es texto normal; 90, texto que baja; 270, texto que sube (sellos, márgenes).
    pub angle: f32,
    pub render_mode: RenderMode,
    /// [`BLACK`] si el archivo no lo declara.
    pub color: Rgba,
    pub source: Source,
    /// En [0, 1]: 1 para el texto nativo o reparado, la del modelo para el OCR.
    pub confidence: f32,
}

/// Trazo o rectángulo fino: rayas de totales, bordes de celda.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stroke {
    pub bbox: BBox,
    pub horizontal: bool,
    /// Word dibuja los bordes como rectángulos rellenos; otros generadores los trazan.
    pub filled: bool,
    pub color: Rgba,
}

/// Rectángulo relleno que no es fino: sombreado de filas, recuadros, máscaras blancas que
/// tapan contenido. Los que cubren casi toda la página (fondos) no se incluyen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fill {
    pub bbox: BBox,
    pub color: Rgba,
}

/// Dónde hay una imagen. Los píxeles no viajan: quien los necesite renderiza la superficie.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImageBox {
    pub bbox: BBox,
}

/// Una zona que lleva a una URL (una anotación de vínculo).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LinkBox {
    pub bbox: BBox,
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Geometry {
    pub width: f32,
    pub height: f32,
    /// `/Rotate` que se aplicó para llegar al espacio de visualización (0, 90, 180, 270).
    pub rotation: u16,
    /// Objetos de texto de la página (≈ operadores `Tj`/`TJ`), dibujen o no algún glifo.
    pub text_objects: u32,
    pub glyphs: Vec<Glyph>,
    pub strokes: Vec<Stroke>,
    pub fills: Vec<Fill>,
    pub images: Vec<ImageBox>,
    pub links: Vec<LinkBox>,
}

impl Geometry {
    pub fn new(width: f32, height: f32) -> Self {
        Geometry { width, height, rotation: 0, text_objects: 0, glyphs: vec![], strokes: vec![], fills: vec![], images: vec![], links: vec![] }
    }
}

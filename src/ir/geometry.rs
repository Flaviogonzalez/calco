use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// An axis-aligned box in points, origin top-left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BBox {
    /// Left edge.
    pub x0: f32,
    /// Top edge.
    pub y0: f32,
    /// Right edge.
    pub x1: f32,
    /// Bottom edge.
    pub y1: f32,
}

impl BBox {
    /// Horizontal extent.
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    /// Vertical extent.
    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    /// Width times height.
    pub fn area(&self) -> f32 {
        self.width() * self.height()
    }

    /// The smallest box containing both.
    pub fn union(self, o: BBox) -> BBox {
        BBox { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
}

/// How a glyph is painted (PDF text render mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    /// Filled: ordinary text.
    Fill,
    /// Stroked outline.
    Stroke,
    /// Filled and stroked.
    FillStroke,
    /// Render mode 3: typical of a prior OCR layer over a scan.
    Invisible,
    /// Used only as a clipping path.
    Clip,
}

/// RGBA, 8 bits per channel.
pub type Rgba = [u8; 4];

/// Opaque black, the default text color.
pub const BLACK: Rgba = [0, 0, 0, 255];

/// Where a glyph's text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The file's text layer, as delivered.
    Native,
    /// The file's text layer, corrected by a strategy (e.g. decoded glyph indices). The trace says which.
    Repaired,
    /// Read by a model (OCR).
    Ocr,
}

/// One glyph, or one OCR word.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Glyph {
    /// One character for native text; the whole word for OCR, which does not know where each letter starts.
    pub text: String,
    /// Bounding box.
    pub bbox: BBox,
    /// Origin on the baseline.
    pub origin: (f32, f32),
    /// Font size in points.
    pub size: f32,
    /// Font name as given by the file; `ocr` for OCR.
    pub font: String,
    /// Resolved by the extractor from format knowledge (for PDF, the font name wins over the declared weight).
    pub bold: bool,
    /// Whether the font is italic.
    pub italic: bool,
    /// Clockwise degrees from the reading horizontal, in [0, 360).
    /// 0 is normal text; 90 runs downward; 270 runs upward (stamps, margins).
    pub angle: f32,
    /// How the glyph is painted.
    pub render_mode: RenderMode,
    /// Opaque black when the file does not declare one.
    pub color: Rgba,
    /// Where the text came from.
    pub source: Source,
    /// In [0, 1]: 1 for native or repaired text, the model's for OCR.
    pub confidence: f32,
}

/// Stroke or thin rectangle: total rules, cell borders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stroke {
    /// Bounding box.
    pub bbox: BBox,
    /// Whether the line runs horizontally.
    pub horizontal: bool,
    /// Word draws borders as filled rectangles; other generators stroke them.
    pub filled: bool,
    /// Stroke or fill color.
    pub color: Rgba,
}

/// Filled rectangle that is not thin: row shading, boxes, white masks over content.
/// Page-sized backgrounds are excluded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fill {
    /// Bounding box.
    pub bbox: BBox,
    /// Fill color.
    pub color: Rgba,
}

/// Where an image is. Pixels are not included: render the surface if you need them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImageBox {
    /// Bounding box.
    pub bbox: BBox,
}

/// An area that links to a URL (a link annotation).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LinkBox {
    /// Clickable area.
    pub bbox: BBox,
    /// Target URL.
    pub uri: String,
}

/// Everything extracted from one surface, before normalization.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Geometry {
    /// Page width in points.
    pub width: f32,
    /// Page height in points.
    pub height: f32,
    /// `/Rotate` applied to reach display space (0, 90, 180, 270).
    pub rotation: u16,
    /// Text objects on the page (≈ `Tj`/`TJ` operators), whether or not they draw a glyph.
    pub text_objects: u32,
    /// Glyphs in content-stream order.
    pub glyphs: Vec<Glyph>,
    /// Strokes and thin rectangles.
    pub strokes: Vec<Stroke>,
    /// Filled areas.
    pub fills: Vec<Fill>,
    /// Image placements.
    pub images: Vec<ImageBox>,
    /// Link annotations.
    pub links: Vec<LinkBox>,
}

impl Geometry {
    /// An empty surface of the given size.
    pub fn new(width: f32, height: f32) -> Self {
        Geometry {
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

use crate::ir::{BBox, Fill, ImageBox, LinkBox, Source, Stroke};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A surface normalized into lines and words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Normal {
    /// Page width in points.
    pub width: f32,
    /// Page height in points.
    pub height: f32,
    /// Top to bottom within each angle; angles ascending.
    pub lines: Vec<Line>,
    /// Strokes and thin rectangles.
    pub strokes: Vec<Stroke>,
    /// Filled areas.
    pub fills: Vec<Fill>,
    /// Image placements.
    pub images: Vec<ImageBox>,
    /// Link annotations.
    pub links: Vec<LinkBox>,
}

/// One line of text at a single angle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Line {
    /// Clockwise degrees, as in `Glyph::angle`: 0, 90, 180 or 270 in practice.
    pub angle: f32,
    /// Baseline position in the reading frame.
    pub baseline: f32,
    /// Bounding box in the reading frame.
    pub bbox: BBox,
    /// Left to right in the reading frame.
    pub words: Vec<Word>,
}

/// One word.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Word {
    /// Text content.
    pub text: String,
    /// Bounding box in the reading frame.
    pub bbox: BBox,
    /// Dominant glyph size, in points.
    pub size: f32,
    /// Family: `ABCDEF+TimesNewRomanPS-BoldMT` → `TimesNewRoman`.
    pub font: String,
    /// Whether the dominant font is bold.
    pub bold: bool,
    /// Whether the dominant font is italic.
    pub italic: bool,
    /// Dominant color as `[r, g, b]`.
    pub color: [u8; 3],
    /// Least trusted source among its glyphs: OCR over repaired, repaired over native.
    pub source: Source,
    /// Lowest glyph confidence, in [0, 1].
    pub confidence: f32,
}

impl Line {
    /// Maps a box from this line's reading frame back to surface coordinates.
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
    /// The surface text, one line per row, words separated by a space.
    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
    }

    /// All words in reading order.
    pub fn words(&self) -> impl Iterator<Item = &Word> {
        self.lines.iter().flat_map(|l| &l.words)
    }
}

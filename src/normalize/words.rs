use crate::ir::{BBox, Geometry, Glyph, RenderMode, Source};

const WORD_GAP: f32 = 0.2;

const GAP_WORD_MIN: f32 = 0.08;
const GAP_INTRA_MAX: f32 = 0.2;
const GAP_JUMP_MIN: f32 = 0.03;

/// A word assembled from glyphs, before it becomes an [`crate::ir::Word`].
#[derive(Debug, Clone)]
pub struct Word {
    /// Text content.
    pub text: String,
    /// Bounding box in the reading frame.
    pub bbox: BBox,
    /// Largest glyph size, in points.
    pub size: f32,
    /// Whether the dominant font is bold.
    pub bold: bool,
    /// Whether the dominant font is italic.
    pub italic: bool,
    /// Least trusted source among its glyphs.
    pub source: Source,
    /// Lowest glyph confidence.
    pub confidence: f32,
    /// Font family.
    pub font: String,
    /// Dominant color as `[r, g, b]`.
    pub color: [u8; 3],
    /// Runs of same-size glyphs: character count, size and lowest bottom edge.
    pub segs: Vec<(usize, f32, f32)>,
}

/// Font family without subset prefix or style: `ABCDEF+TimesNewRomanPS-BoldMT` → `TimesNewRoman`.
pub fn family(name: &str) -> String {
    let name = match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    };
    let name = name.trim_start_matches('*');
    let name = name.split(',').next().unwrap_or(name);
    let mut base = name.split('-').next().unwrap_or(name).trim().to_string();
    for suffix in ["PSMT", "MT", "PS"] {
        if base.len() > suffix.len() + 2
            && let Some(b) = base.strip_suffix(suffix)
        {
            base = b.to_string();
            break;
        }
    }
    if base.is_empty() { name.to_string() } else { base }
}

/// Words sharing a baseline.
#[derive(Debug, Clone)]
pub struct Line {
    /// Baseline position in the reading frame.
    pub baseline: f32,
    /// Words, left to right.
    pub words: Vec<Word>,
}

impl Line {
    /// Bounding box of its words.
    pub fn bbox(&self) -> BBox {
        union(self.words.iter().map(|w| w.bbox))
    }

    /// Largest word size, in points.
    pub fn size(&self) -> f32 {
        self.words.iter().map(|w| w.size).fold(0.0, f32::max)
    }

    /// Vertical center of its bounding box.
    pub fn centre(&self) -> f32 {
        let b = self.bbox();
        (b.y0 + b.y1) / 2.0
    }
}

pub(crate) fn union(mut boxes: impl Iterator<Item = BBox>) -> BBox {
    let first = boxes.next().unwrap_or(BBox { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 });
    boxes.fold(first, BBox::union)
}

/// Visible glyphs grouped by reading angle and rotated into each group's reading frame, angles ascending.
pub fn readable(g: &Geometry) -> Vec<(f32, Vec<Glyph>)> {
    let over_image = |b: &BBox| {
        let (cx, cy) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
        g.images.iter().any(|i| i.bbox.x0 <= cx && cx <= i.bbox.x1 && i.bbox.y0 <= cy && cy <= i.bbox.y1)
    };
    let mut groups: Vec<(f32, Vec<Glyph>)> = Vec::new();
    for gl in &g.glyphs {
        if matches!(gl.render_mode, RenderMode::Invisible | RenderMode::Clip) && !over_image(&gl.bbox) {
            continue;
        }
        let angle = gl.angle.round().rem_euclid(360.0);
        let angle = if angle <= 1.0 || angle >= 359.0 { 0.0 } else { angle };
        let gl = if angle == 0.0 { gl.clone() } else { unrotate(gl, angle) };
        match groups.iter_mut().find(|(a, _)| *a == angle) {
            Some((_, v)) => v.push(gl),
            None => groups.push((angle, vec![gl])),
        }
    }
    groups.sort_by(|a, b| a.0.total_cmp(&b.0));
    groups
}

fn unrotate(g: &Glyph, angle: f32) -> Glyph {
    let (s, c) = angle.to_radians().sin_cos();
    let rot = |(x, y): (f32, f32)| (x * c + y * s, -x * s + y * c);
    let b = g.bbox;
    let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)].map(rot);
    let xs = corners.map(|p| p.0);
    let ys = corners.map(|p| p.1);
    let min = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
    let max = |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max);
    Glyph { bbox: BBox { x0: min(xs), y0: min(ys), x1: max(xs), y1: max(ys) }, origin: rot(g.origin), ..g.clone() }
}

pub(crate) fn gap_threshold(row: &[&Glyph]) -> f32 {
    let mut gs: Vec<f32> = row.windows(2).map(|w| (w[1].bbox.x0 - w[0].bbox.x1) / size(w[1])).filter(|g| *g < 1.0).collect();
    gs.sort_by(f32::total_cmp);
    let best =
        gs.windows(2).filter(|w| w[1] >= GAP_WORD_MIN && w[0] <= GAP_INTRA_MAX).max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])));
    match best {
        Some(w) if w[1] - w[0] >= GAP_JUMP_MIN => (w[0] + w[1]) / 2.0,
        _ => WORD_GAP,
    }
}

fn fake_bold(p: &Glyph, g: &Glyph) -> bool {
    let shift = (p.bbox.x0 - g.bbox.x0).abs();
    shift < 0.25 * size(g) && shift < 0.5 * p.bbox.width()
}

pub(crate) fn weakest(a: Source, b: Source) -> Source {
    let rank = |s: Source| match s {
        Source::Native => 0,
        Source::Repaired => 1,
        Source::Ocr => 2,
    };
    if rank(b) > rank(a) { b } else { a }
}

pub(crate) fn size(g: &Glyph) -> f32 {
    if g.size > 0.5 { g.size } else { g.bbox.height().max(1.0) }
}

/// Groups glyphs already in one reading frame into lines and words.
pub fn lines(glyphs: &[Glyph]) -> Vec<Line> {
    let mut gs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.is_empty()).collect();
    gs.sort_by(|a, b| a.origin.1.total_cmp(&b.origin.1).then(a.origin.0.total_cmp(&b.origin.0)));

    let mut rows: Vec<(f32, BBox, Vec<&Glyph>)> = Vec::new();
    for g in gs {
        let joins = rows.last().is_some_and(|(base, bbox, row)| {
            let near = (g.origin.1 - base).abs() < 0.3 * size(g).max(size(row[0]));
            let ocr = g.source == Source::Ocr && row[0].source == Source::Ocr;
            let overlap = g.bbox.y1.min(bbox.y1) - g.bbox.y0.max(bbox.y0);
            near || (ocr && overlap > 0.5 * g.bbox.height().min(bbox.height()))
        });
        if joins {
            let (base, bbox, row) = rows.last_mut().unwrap();
            *base = (*base * row.len() as f32 + g.origin.1) / (row.len() + 1) as f32;
            *bbox = bbox.union(g.bbox);
            row.push(g);
        } else {
            rows.push((g.origin.1, g.bbox, vec![g]));
        }
    }

    let mut out = Vec::new();
    for (_, _, mut row) in rows {
        row.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
        let word_gap = if row.iter().any(|g| g.text.trim().is_empty()) { WORD_GAP } else { gap_threshold(&row) };
        let mut words: Vec<Word> = Vec::new();
        let mut prev: Option<&Glyph> = None;
        let mut split_next = false;
        for g in row {
            if g.text.trim().is_empty() {
                split_next = true;
                continue;
            }
            if prev.is_some_and(|p| p.text == g.text && fake_bold(p, g) && p.source != Source::Ocr) {
                continue;
            }
            let gap = prev.map_or(f32::MAX, |p| g.bbox.x0 - p.bbox.x1);
            let ocr = g.source == Source::Ocr || prev.is_some_and(|p| p.source == Source::Ocr);
            let by_gap = gap > word_gap * size(g);
            if words.is_empty() || split_next || ocr || by_gap {
                let color = [g.color[0], g.color[1], g.color[2]];
                words.push(Word {
                    text: String::new(),
                    bbox: g.bbox,
                    size: size(g),
                    bold: true,
                    italic: true,
                    source: Source::Native,
                    confidence: 1.0,
                    font: family(&g.font),
                    color,
                    segs: vec![],
                });
            }
            let w = words.last_mut().unwrap();
            let n = g.text.chars().count();
            match w.segs.last_mut() {
                Some(seg) if (seg.1 - size(g)).abs() < 0.05 * seg.1 => {
                    seg.0 += n;
                    seg.2 = seg.2.max(g.bbox.y1);
                }
                _ => w.segs.push((n, size(g), g.bbox.y1)),
            }
            w.text.push_str(&g.text);
            w.bbox = w.bbox.union(g.bbox);
            w.size = w.size.max(size(g));
            w.bold &= g.bold;
            w.italic &= g.italic;
            w.source = weakest(w.source, g.source);
            w.confidence = w.confidence.min(g.confidence);
            prev = Some(g);
            split_next = false;
        }
        if !words.is_empty() {
            let baseline = words.iter().map(|w| w.bbox.y1).fold(f32::MIN, f32::max);
            out.push(Line { baseline, words });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn glyph(text: &str, x0: f32, y1: f32, size: f32) -> Glyph {
        let w = 0.5 * size * text.chars().count() as f32;
        Glyph {
            text: text.into(),
            bbox: BBox { x0, y0: y1 - size, x1: x0 + w, y1 },
            origin: (x0, y1),
            size,
            font: "Arial".into(),
            bold: false,
            italic: false,
            angle: 0.0,
            render_mode: RenderMode::Fill,
            color: crate::ir::BLACK,
            source: Source::Native,
            confidence: 1.0,
        }
    }

    #[test]
    fn glyphs_become_words_by_gap_and_real_spaces() {
        let gs = vec![
            glyph("a", 10.0, 20.0, 10.0),
            glyph("b", 15.0, 20.0, 10.0),
            glyph(" ", 20.0, 20.0, 10.0),
            glyph("c", 21.0, 20.0, 10.0),
            glyph("d", 26.0, 20.0, 10.0),
            glyph("e", 60.0, 20.5, 10.0),
        ];
        let ls = lines(&gs);
        assert_eq!(ls.len(), 1);
        assert_eq!(ls[0].words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["ab", "cd", "e"]);
    }

    #[test]
    fn font_family_drops_subset_style_and_foundry() {
        assert_eq!(family("ABCDEF+Arial-BoldMT"), "Arial");
        assert_eq!(family("TimesNewRomanPS-BoldMT"), "TimesNewRoman");
        assert_eq!(family("Cambria,Bold"), "Cambria");
        assert_eq!(family("*Tahoma-Bold-12356"), "Tahoma");
        assert_eq!(family("Arial Black"), "Arial Black");
        assert_eq!(family("ArialMT"), "Arial");
    }

    #[test]
    fn a_word_takes_the_weakest_source_and_lowest_confidence() {
        let mut b = glyph("b", 15.0, 20.0, 10.0);
        b.source = Source::Repaired;
        b.confidence = 0.8;
        let w = &lines(&[glyph("a", 10.0, 20.0, 10.0), b])[0].words[0];
        assert_eq!((w.text.as_str(), w.source, w.confidence), ("ab", Source::Repaired, 0.8));
    }

    #[test]
    fn fake_bold_duplicates_are_dropped() {
        let gs =
            vec![glyph("T", 10.0, 20.0, 10.0), glyph("T", 10.3, 20.0, 10.0), glyph("o", 15.0, 20.0, 10.0), glyph("o", 15.3, 20.0, 10.0)];
        assert_eq!(lines(&gs)[0].words[0].text, "To");
    }

    #[test]
    fn a_narrow_double_l_is_not_fake_bold() {
        let mut gs =
            vec![glyph("e", 10.0, 20.0, 10.0), glyph("l", 15.6, 20.0, 10.0), glyph("l", 18.0, 20.0, 10.0), glyph("a", 20.4, 20.0, 10.0)];
        for g in &mut gs[1..3] {
            g.bbox.x1 = g.bbox.x0 + 2.2;
        }
        assert_eq!(lines(&gs)[0].words[0].text, "ella");
    }

    #[test]
    fn rotated_text_reads_left_to_right_after_unrotating() {
        let mut gs: Vec<Glyph> = ["S", "E", "L", "L", "O"]
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let y = 100.0 + i as f32 * 6.0;
                let mut g = glyph(t, 50.0, y + 5.0, 10.0);
                g.bbox = BBox { x0: 45.0, y0: y, x1: 55.0, y1: y + 5.0 };
                g.origin = (55.0, y);
                g.angle = 90.0;
                g
            })
            .collect();
        gs.reverse();
        let page = Geometry { glyphs: gs, ..Geometry::new(200.0, 200.0) };
        let groups = readable(&page);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, 90.0);
        let ls = lines(&groups[0].1);
        assert_eq!(ls.len(), 1);
        assert_eq!(ls[0].words.iter().map(|w| w.text.as_str()).collect::<String>(), "SELLO");
    }
}

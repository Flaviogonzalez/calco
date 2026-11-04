//! Glifos → palabras → líneas, solo con geometría.

use ir::{BBox, Glyph, SurfaceGeometry, RenderMode};

/// Fracción del tamaño de fuente a partir de la cual un hueco entre glifos separa palabras,
/// en una línea con espacios reales (que ya marcan los cortes) o sin un salto claro.
const WORD_GAP: f32 = 0.2;

/// Corte bimodal: el grupo de huecos entre palabras empieza en al menos 0,08 × tamaño, el
/// de huecos dentro de una palabra termina en 0,2 como mucho, y el salto entre los dos es
/// de al menos 0,03. Calibrado con `examples/wordgap.rs` sobre 1.669 páginas nativas a las
/// que se les quitaron los espacios: la cobertura de los cortes pasa de 0,982 (umbral fijo)
/// a 0,999, con la misma precisión (0,955).
const GAP_WORD_MIN: f32 = 0.08;
const GAP_INTRA_MAX: f32 = 0.2;
const GAP_JUMP_MIN: f32 = 0.03;

#[derive(Debug, Clone)]
pub struct Word {
    pub text: String,
    pub bbox: BBox,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub confidence: Option<f32>,
    /// La familia de la fuente de su primer glifo (`family`).
    pub font: String,
    /// El color de su primer glifo, `[r, g, b]`; negro si el PDF no lo dice.
    pub color: [u8; 3],
    /// Tramos de glifos seguidos del mismo tamaño: (caracteres, tamaño, borde inferior). Un
    /// superíndice pegado ("pesos¹") es un tramo más chico y más alto.
    pub segs: Vec<(usize, f32, f32)>,
}

/// La familia de una fuente de PDF: sin el prefijo del subconjunto (`ABCDEF+`), sin la marca
/// de las fuentes sintéticas (`*Tahoma-Bold-12356`), sin el estilo (`,Bold`, `-BoldMT`) ni los
/// sufijos de la fundición (`MT`, `PS`). `TimesNewRomanPS-BoldMT` → `TimesNewRoman`.
pub fn family(name: &str) -> String {
    let name = match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    };
    let name = name.trim_start_matches('*');
    let name = name.split(',').next().unwrap_or(name);
    // Lo que va después del primer guion es estilo o un número de la herramienta.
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

#[derive(Debug, Clone)]
pub struct Line {
    pub baseline: f32,
    pub words: Vec<Word>,
}

impl Line {
    pub fn bbox(&self) -> BBox {
        union(self.words.iter().map(|w| w.bbox))
    }

    pub fn size(&self) -> f32 {
        self.words.iter().map(|w| w.size).fold(0.0, f32::max)
    }

    pub fn centre(&self) -> f32 {
        let b = self.bbox();
        (b.y0 + b.y1) / 2.0
    }
}

pub fn union(mut boxes: impl Iterator<Item = BBox>) -> BBox {
    let first = boxes.next().unwrap_or(BBox { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 });
    boxes.fold(first, BBox::union)
}

/// Los glifos legibles de la página, agrupados por ángulo (el horizontal primero) y llevados
/// a un marco donde se leen de izquierda a derecha.
///
/// El texto invisible (modo 3) solo cuenta si está sobre una imagen: es el OCR previo de un
/// escaneo. En otro lugar es texto que el autor escondió y no se lee.
pub fn readable(g: &SurfaceGeometry) -> Vec<(f32, Vec<Glyph>)> {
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

/// El glifo en un marco girado `-angle`, donde su texto queda horizontal.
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

/// Umbral de corte para una línea sin espacios reales: los huecos entre glifos suelen
/// formar dos grupos (dentro de una palabra y entre palabras) y el corte va en el salto más
/// grande entre los dos. Si no hay un salto claro, el umbral fijo.
fn gap_threshold(row: &[&Glyph]) -> f32 {
    let mut gs: Vec<f32> = row.windows(2).map(|w| (w[1].bbox.x0 - w[0].bbox.x1) / size(w[1])).filter(|g| *g < 1.0).collect();
    gs.sort_by(f32::total_cmp);
    let best = gs.windows(2).filter(|w| w[1] >= GAP_WORD_MIN && w[0] <= GAP_INTRA_MAX).max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])));
    match best {
        Some(w) if w[1] - w[0] >= GAP_JUMP_MIN => (w[0] + w[1]) / 2.0,
        _ => WORD_GAP,
    }
}

/// Lo que dice el nombre de la fuente manda: el peso que informa el PDF no es confiable
/// (pdfium da 740 para Times-Roman, 615 para Arial-BoldMT y miles para las fuentes CID). El
/// peso solo decide cuando el nombre no dice nada (`CIDFont+F3`, `F1`) y es un peso posible.
fn bold(g: &Glyph) -> bool {
    let name = g.font.to_lowercase();
    if ["bold", "black", "heavy", "semibold", "demi"].iter().any(|k| name.contains(k)) {
        return true;
    }
    generic_font(&g.font) && g.weight.is_some_and(|w| (600..=1000).contains(&w))
}

/// Un nombre de fuente que no dice la familia: `CIDFont+F3`, `F1`, `T1_0`.
fn generic_font(font: &str) -> bool {
    let name = font.split_once('+').map_or(font, |(_, rest)| rest);
    let mut chars = name.chars();
    name.starts_with("CIDFont") || (chars.next().is_some_and(|c| c.is_ascii_uppercase()) && chars.all(|c| c.is_ascii_digit() || c == '_') && name.len() <= 5)
}

fn size(g: &Glyph) -> f32 {
    if g.size > 0.5 { g.size } else { g.bbox.height().max(1.0) }
}

/// Cómo se cortan las palabras dentro de una línea.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cut {
    /// Espacios reales y huecos: lo que usa Layout.
    Geometry,
    /// Solo espacios reales: la referencia contra la que se mide el corte por huecos.
    SpacesOnly,
}

/// Líneas de arriba hacia abajo, cada una con sus palabras de izquierda a derecha.
pub fn lines(glyphs: &[Glyph]) -> Vec<Line> {
    lines_with(glyphs, Cut::Geometry)
}

pub fn lines_with(glyphs: &[Glyph], cut: Cut) -> Vec<Line> {
    // Tesseract lee los bordes verticales de una tabla como "|": son trazos, no texto.
    let rule = |g: &Glyph| g.confidence.is_some() && g.text.chars().all(|c| c == '|');
    let mut gs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.is_empty() && !rule(g)).collect();
    gs.sort_by(|a, b| a.origin.1.total_cmp(&b.origin.1).then(a.origin.0.total_cmp(&b.origin.0)));

    // Una línea junta baselines dentro de 0,3 × tamaño. Las palabras de OCR tienen la
    // baseline en el borde inferior de su caja, que baja con los descendentes: para ellas
    // alcanza con que las cajas se superpongan en más de la mitad.
    let mut rows: Vec<(f32, BBox, Vec<&Glyph>)> = Vec::new();
    for g in gs {
        let joins = rows.last().is_some_and(|(base, bbox, row)| {
            let near = (g.origin.1 - base).abs() < 0.3 * size(g).max(size(row[0]));
            let ocr = g.confidence.is_some() && row[0].confidence.is_some();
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
            // Negrita falsa: el mismo glifo dibujado dos veces, apenas corrido.
            if prev.is_some_and(|p| p.text == g.text && (p.bbox.x0 - g.bbox.x0).abs() < 0.25 * size(g) && p.confidence.is_none()) {
                continue;
            }
            let gap = prev.map_or(f32::MAX, |p| g.bbox.x0 - p.bbox.x1);
            // Las palabras de OCR ya vienen cortadas: nunca se pegan entre sí.
            let ocr = g.confidence.is_some() || prev.is_some_and(|p| p.confidence.is_some());
            let by_gap = cut == Cut::Geometry && gap > word_gap * size(g);
            if words.is_empty() || split_next || ocr || by_gap {
                let color = g.color.map_or([0, 0, 0], |c| [c[0], c[1], c[2]]);
                words.push(Word { text: String::new(), bbox: g.bbox, size: size(g), bold: true, italic: true, confidence: None, font: family(&g.font), color, segs: vec![] });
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
            w.bold &= bold(g);
            w.italic &= g.italic;
            w.confidence = match (w.confidence, g.confidence) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            prev = Some(g);
            split_next = false;
        }
        // Un símbolo de moneda pegado al número que le sigue forma una sola palabra: "$ 1.234"
        // se alinea en columnas como un importe.
        let mut k = 0;
        while k + 1 < words.len() {
            let gap = words[k + 1].bbox.x0 - words[k].bbox.x1;
            if ir::token::is_currency(&words[k].text) && gap < 1.5 * words[k].size && ir::token::number_like(&words[k + 1].text) {
                let next = words.remove(k + 1);
                let w = &mut words[k];
                w.text = format!("{} {}", w.text, next.text);
                // El espacio que se agrega va con el tramo del número.
                let mut segs = next.segs;
                if let Some(first) = segs.first_mut() {
                    first.0 += 1;
                }
                w.segs.extend(segs);
                w.bbox = w.bbox.union(next.bbox);
                w.bold &= next.bold;
                w.confidence = match (w.confidence, next.confidence) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
            k += 1;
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
            weight: Some(400),
            italic: false,
            angle: 0.0,
            render_mode: RenderMode::Fill,
            color: None,
            object: None,
            confidence: None,
        }
    }

    #[test]
    fn glyphs_become_words_by_gap_and_real_spaces() {
        // "ab cd" con un espacio real, y "ef" lejos.
        let gs = vec![glyph("a", 10.0, 20.0, 10.0), glyph("b", 15.0, 20.0, 10.0), glyph(" ", 20.0, 20.0, 10.0), glyph("c", 21.0, 20.0, 10.0), glyph("d", 26.0, 20.0, 10.0), glyph("e", 60.0, 20.5, 10.0)];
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
    fn bold_comes_from_the_font_name_not_the_declared_weight() {
        let with = |font: &str, weight: u16| Glyph { font: font.into(), weight: Some(weight), ..glyph("a", 0.0, 10.0, 10.0) };
        // Pesos que informa pdfium en el corpus CNV.
        assert!(!bold(&with("Times-Roman", 740)));
        assert!(!bold(&with("ABCDEF+ArialMT", 695)));
        assert!(bold(&with("Arial-BoldMT", 615)));
        assert!(bold(&with("Arial,Bold", 400)));
        // Un nombre genérico no dice nada: decide el peso, si es posible.
        assert!(bold(&with("CIDFont+F1", 700)));
        assert!(!bold(&with("CIDFont+F3", 4444)));
        assert!(!bold(&with("F2", 400)));
    }

    #[test]
    fn fake_bold_duplicates_are_dropped() {
        let gs = vec![glyph("T", 10.0, 20.0, 10.0), glyph("T", 10.3, 20.0, 10.0), glyph("o", 15.0, 20.0, 10.0), glyph("o", 15.3, 20.0, 10.0)];
        assert_eq!(lines(&gs)[0].words[0].text, "To");
    }

    #[test]
    fn rotated_text_reads_left_to_right_after_unrotating() {
        // Texto que baja (90°): cada glifo más abajo que el anterior.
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
        let page = SurfaceGeometry { glyphs: gs, ..SurfaceGeometry::new(200.0, 200.0) };
        let groups = readable(&page);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, 90.0);
        let ls = lines(&groups[0].1);
        assert_eq!(ls.len(), 1);
        assert_eq!(ls[0].words.iter().map(|w| w.text.as_str()).collect::<String>(), "SELLO");
    }
}

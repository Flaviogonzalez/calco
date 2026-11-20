//! Normalización: el backend crudo de un documento (la geometría de cada superficie, tal
//! como la dio el adaptador) entra y sale el backend normalizado (`ir::Normalized`): los
//! glifos legibles agrupados en palabras y líneas, con el formato resuelto por palabra.
//!
//! Solo geometría: no arma bloques, no detecta tablas ni títulos y no usa el idioma. Las
//! decisiones (qué glifo se descarta, dónde se corta una palabra, qué es una línea) viven en
//! [`words`] y están calibradas sobre el corpus CNV.

pub mod words;

use broker::Ctx;
use ir::{Back, Hash, Lineage, NORMAL_VERSION, NormalLine, NormalRef, NormalSurface, NormalWord, Normalized, Surface, SurfaceGeometry};
use std::io;

/// Nombre con versión, para el linaje.
pub const NAME: &str = concat!("normalize@", env!("CARGO_PKG_VERSION"));

/// Una superficie normalizada.
pub fn surface(g: &SurfaceGeometry) -> NormalSurface {
    let mut lines = Vec::new();
    for (angle, glyphs) in words::readable(g) {
        for l in words::lines(&glyphs) {
            let bbox = l.bbox();
            let words = l
                .words
                .into_iter()
                .map(|w| NormalWord {
                    ocr: w.confidence.is_some(),
                    confidence: w.confidence.unwrap_or(1.0),
                    text: w.text,
                    bbox: w.bbox,
                    size: w.size,
                    font: w.font,
                    bold: w.bold,
                    italic: w.italic,
                    color: w.color,
                })
                .filter_map(leader_dots)
                .map(ocr_amount)
                .collect::<Vec<_>>();
            if words.is_empty() {
                continue;
            }
            lines.push(NormalLine { angle, baseline: l.baseline, bbox, words });
        }
    }
    NormalSurface {
        normal_version: NORMAL_VERSION,
        width: g.width,
        height: g.height,
        lines,
        strokes: g.strokes.clone(),
        fills: g.fills.clone(),
        images: g.images.clone(),
        links: g.links.clone(),
    }
}

/// Un importe leído por OCR con la puntuación del borde mal: Tesseract pierde el paréntesis
/// de cierre de los negativos (`(808.781.131`) y pega una comilla o una barra del borde de la
/// celda (`(52.380.464'`, `13.132.111.467|`). Los dígitos casi siempre están bien (ver
/// `docs/experimentos/ocr-importes.md`), así que se arregla solo la forma: sin la basura del
/// final y, si abre paréntesis y no lo cierra, cerrado. El texto nativo no se toca.
fn ocr_amount(mut w: NormalWord) -> NormalWord {
    if !w.ocr {
        return w;
    }
    let t = w.text.trim_end_matches(['\'', '|', '`', '´', '’']);
    let body = t.trim_start_matches('(').trim_end_matches(')');
    let digits = body.chars().filter(char::is_ascii_digit).count();
    let shaped = digits >= 4 && body.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') && body.starts_with(|c: char| c.is_ascii_digit());
    if !shaped {
        return w;
    }
    w.text = if t.starts_with('(') && !t.ends_with(')') { format!("{t})") } else { t.to_string() };
    w
}

/// Letras que Tesseract inventa al leer una corrida de puntos guía (`......eeemene`).
const LEADER_NOISE: &str = ".,:;-_eéecmnrvwuiolstad1'´`";

/// Los puntos guía que el OCR leyó como letras: en una palabra de OCR, desde la primera
/// corrida de 4 o más puntos, si lo que sigue es solo relleno, se corta. Queda el rótulo
/// (`EFECTIVO......eeemene` → `EFECTIVO`, con la caja recortada en proporción) o nada, si la
/// palabra era toda guía. El texto nativo no se toca: sus puntos guía son texto de verdad.
fn leader_dots(mut w: NormalWord) -> Option<NormalWord> {
    if !w.ocr {
        return Some(w);
    }
    let Some(at) = w.text.find("....") else { return Some(w) };
    let tail = &w.text[at..];
    if !tail.chars().all(|c| LEADER_NOISE.contains(c)) {
        return Some(w);
    }
    let head = w.text[..at].trim_end_matches(['.', ' ']).to_string();
    if head.chars().count() < 2 {
        return None;
    }
    let share = head.chars().count() as f32 / w.text.chars().count() as f32;
    w.bbox.x1 = w.bbox.x0 + w.bbox.width() * share;
    w.text = head;
    Some(w)
}

/// Normaliza el `Back` guardado en `back`: cada superficie va al store con su linaje y el
/// `Normalized` también. Devuelve su hash y el documento.
pub fn document(back: Hash, ctx: &Ctx) -> io::Result<(Hash, Normalized)> {
    let b: Back = ctx.get_json(&back)?;
    let surfaces = ctx.par_map(
        b.surfaces.clone(),
        || (),
        |_, s| -> io::Result<NormalRef> {
            match s {
                Surface::Missing { reason } => Ok(NormalRef::Missing { reason }),
                Surface::Drawn { geometry, .. } => {
                    let g: SurfaceGeometry = ctx.get_json(&geometry)?;
                    let n = surface(&g);
                    let words: usize = n.lines.iter().map(|l| l.words.len()).sum();
                    let normal = ctx.put_json(&n, |h| Lineage { entity: h, generated_by: NAME.into(), derived_from: vec![geometry], provenance: Some(format!("{} líneas, {words} palabras", n.lines.len())) })?;
                    Ok(NormalRef::Drawn { normal })
                }
            }
        },
    );
    let surfaces = surfaces.into_iter().collect::<io::Result<Vec<_>>>()?;
    let doc = Normalized { normal_version: NORMAL_VERSION, origin: b.origin, back, surfaces };
    let h = ctx.put_json(&doc, |h| Lineage { entity: h, generated_by: NAME.into(), derived_from: vec![back], provenance: None })?;
    Ok((h, doc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{BBox, Glyph, RenderMode};

    fn glyph(text: &str, x0: f32, y1: f32) -> Glyph {
        Glyph {
            text: text.into(),
            bbox: BBox { x0, y0: y1 - 10.0, x1: x0 + 5.0, y1 },
            origin: (x0, y1),
            size: 10.0,
            font: "ABCDEF+Arial-BoldMT".into(),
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
    fn a_surface_becomes_lines_of_words_and_drops_orphan_invisible_text() {
        let mut g = SurfaceGeometry::new(100.0, 100.0);
        g.glyphs = vec![glyph("a", 10.0, 20.0), glyph("b", 15.0, 20.0), glyph("c", 40.0, 20.0), glyph("d", 10.0, 40.0)];
        g.glyphs.push(Glyph { render_mode: RenderMode::Invisible, ..glyph("x", 10.0, 60.0) });
        let n = surface(&g);
        assert_eq!(n.text(), "ab c\nd");
        let w = &n.lines[0].words[0];
        assert_eq!((w.font.as_str(), w.bold, w.ocr, w.confidence), ("Arial", true, false, 1.0));
    }

    #[test]
    fn ocr_amounts_get_their_edges_fixed() {
        let ocr = |text: &str| NormalWord { text: text.into(), bbox: BBox::default(), size: 9.0, font: "ocr".into(), bold: false, italic: false, color: [0, 0, 0], ocr: true, confidence: 0.9 };
        let fixed = |t: &str| ocr_amount(ocr(t)).text;
        assert_eq!(fixed("(808.781.131"), "(808.781.131)");
        assert_eq!(fixed("(52.380.464'"), "(52.380.464)");
        assert_eq!(fixed("13.132.111.467|"), "13.132.111.467");
        assert_eq!(fixed("(1.023.160)"), "(1.023.160)");
        // Lo que no tiene forma de importe no se toca.
        assert_eq!(fixed("(Nota"), "(Nota");
        assert_eq!(fixed("(12"), "(12");
        assert_eq!(fixed("Junio'"), "Junio'");
        // Ni el texto nativo.
        assert_eq!(ocr_amount(NormalWord { ocr: false, ..ocr("(808.781.131") }).text, "(808.781.131");
    }

    #[test]
    fn ocr_leader_dots_read_as_letters_are_cut() {
        let ocr = |text: &str| Glyph { confidence: Some(0.7), bbox: BBox { x0: 0.0, y0: 0.0, x1: 100.0, y1: 10.0 }, ..glyph(text, 0.0, 10.0) };
        let mut g = SurfaceGeometry::new(200.0, 200.0);
        g.glyphs = vec![ocr("EFECTIVO..................e.eeeeemeene")];
        let w = &surface(&g).lines[0].words[0];
        assert_eq!(w.text, "EFECTIVO");
        assert!(w.bbox.x1 < 30.0, "la caja se recorta: {:?}", w.bbox);
        // Toda guía: la palabra se va (y la línea, si queda vacía).
        g.glyphs = vec![ocr("..............eercereereereevecvecerene")];
        assert!(surface(&g).lines.is_empty());
        // Puntos seguidos de algo que no es relleno: no se toca.
        g.glyphs = vec![ocr("Total....1.234.567")];
        assert_eq!(surface(&g).lines[0].words[0].text, "Total....1.234.567");
        // Texto nativo con puntos guía: es texto.
        g.glyphs = vec![Glyph { text: "temporarias....".into(), ..glyph("t", 0.0, 10.0) }];
        assert_eq!(surface(&g).lines[0].words[0].text, "temporarias....");
    }

    #[test]
    fn rotated_text_gets_its_own_lines_with_the_angle() {
        let mut g = SurfaceGeometry::new(100.0, 100.0);
        g.glyphs = vec![glyph("a", 10.0, 20.0), Glyph { angle: 90.0, ..glyph("z", 50.0, 50.0) }];
        let n = surface(&g);
        let angles: Vec<f32> = n.lines.iter().map(|l| l.angle).collect();
        assert_eq!(angles, [0.0, 90.0]);
    }
}

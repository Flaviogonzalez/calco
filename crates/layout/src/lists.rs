//! Párrafos → listas, por el marcador con que empieza cada uno: una viñeta (`•`, `-`) o un
//! número, una letra o un romano con su delimitador (`1.`, `a)`, `(iv)`). Dos o más párrafos
//! seguidos de la misma hoja, con el mismo tipo de marcador, alineados y numerados en orden,
//! son una lista. El marcador sale del texto del ítem: lo dice `numbering`.

use ir::{Block, BBox, Delimiter, List, Numbering, Run, Source, TextBlock, merge_runs};

/// Un marcador al principio de un párrafo.
#[derive(Debug, Clone, PartialEq)]
struct Marker {
    /// Caracteres que ocupa, con el espacio que lo sigue.
    len: usize,
    /// `None` en una viñeta; si no, el texto del número o la letra.
    label: Option<String>,
    delimiter: Delimiter,
}

const BULLETS: [char; 11] = ['•', '●', '▪', '■', '○', '◦', '‣', '∙', '-', '–', '—'];

fn marker(text: &str) -> Option<Marker> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if BULLETS.contains(&first) && chars.next() == Some(' ') {
        return Some(Marker { len: 2, label: None, delimiter: Delimiter::None });
    }
    let (open, rest) = match text.strip_prefix('(') {
        Some(r) => (true, r),
        None => (false, text),
    };
    let label: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    let after = &rest[label.len()..];
    let delimiter = match (open, after.chars().next()?) {
        (true, ')') => Delimiter::Parens,
        (false, ')') => Delimiter::Paren,
        (false, '.') => Delimiter::Period,
        _ => return None,
    };
    let numeric = !label.is_empty() && label.len() <= 3 && label.chars().all(|c| c.is_ascii_digit());
    let alpha = label.len() == 1 && label.chars().all(|c| c.is_ascii_alphabetic());
    let roman = !label.is_empty() && label.len() <= 6 && label.chars().all(|c| "ivxlcdmIVXLCDM".contains(c));
    if !(numeric || alpha || roman) || !after[1..].starts_with(' ') {
        return None;
    }
    Some(Marker { len: (open as usize) + label.chars().count() + 2, label: Some(label), delimiter })
}

fn roman_value(s: &str) -> Option<u32> {
    let v = |c: char| match c.to_ascii_lowercase() {
        'i' => Some(1),
        'v' => Some(5),
        'x' => Some(10),
        'l' => Some(50),
        'c' => Some(100),
        'd' => Some(500),
        'm' => Some(1000),
        _ => None,
    };
    let ds: Vec<u32> = s.chars().map(v).collect::<Option<_>>()?;
    let mut total = 0i64;
    for (i, d) in ds.iter().enumerate() {
        if ds.get(i + 1).is_some_and(|n| n > d) {
            total -= *d as i64;
        } else {
            total += *d as i64;
        }
    }
    (total > 0).then_some(total as u32)
}

/// El valor de cada etiqueta según una numeración, si todas se leen así.
fn values(labels: &[&str], n: Numbering) -> Option<Vec<u32>> {
    labels
        .iter()
        .map(|l| match n {
            Numbering::Decimal => l.parse().ok().filter(|_| l.chars().all(|c| c.is_ascii_digit())),
            Numbering::LowerAlpha if l.len() == 1 && l.chars().all(|c| c.is_ascii_lowercase()) => Some(l.as_bytes()[0] as u32 - b'a' as u32 + 1),
            Numbering::UpperAlpha if l.len() == 1 && l.chars().all(|c| c.is_ascii_uppercase()) => Some(l.as_bytes()[0] as u32 - b'A' as u32 + 1),
            Numbering::LowerRoman if l.chars().all(|c| c.is_ascii_lowercase()) => roman_value(l),
            Numbering::UpperRoman if l.chars().all(|c| c.is_ascii_uppercase()) => roman_value(l),
            _ => None,
        })
        .collect()
}

/// La numeración que lee las etiquetas como una secuencia de a uno: primero los números,
/// después las letras y por último los romanos (`c` es una letra salvo que siga a `b`).
fn numbering(labels: &[&str]) -> Option<(Numbering, u32)> {
    use Numbering::*;
    [Decimal, LowerAlpha, UpperAlpha, LowerRoman, UpperRoman].into_iter().find_map(|n| {
        let v = values(labels, n)?;
        (!v.is_empty() && v.windows(2).all(|w| w[1] == w[0] + 1)).then(|| (n, v[0]))
    })
}

/// El ítem sin su marcador: el texto y los tramos pierden sus primeros `k` caracteres.
fn without_marker(mut t: TextBlock, k: usize) -> TextBlock {
    t.text = t.text.chars().skip(k).collect();
    let mut left = k as u32;
    let runs: Vec<Run> = t
        .runs
        .into_iter()
        .map(|mut r| {
            let cut = r.len.min(left);
            r.len -= cut;
            left -= cut;
            r
        })
        .collect();
    t.runs = merge_runs(runs);
    t
}

fn left(t: &TextBlock) -> Option<f32> {
    let s = t.source.first_surface()?;
    t.source.bbox_on(s).map(|b| b.x0)
}

/// Junta en listas los párrafos seguidos con marcadores del mismo tipo.
pub fn group(blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    let mut run: Vec<(TextBlock, Marker)> = Vec::new();
    let flush = |run: &mut Vec<(TextBlock, Marker)>, out: &mut Vec<Block>| {
        let items = std::mem::take(run);
        let labels: Vec<&str> = items.iter().filter_map(|(_, m)| m.label.as_deref()).collect();
        let kind = if items.first().is_some_and(|(_, m)| m.label.is_none()) { Some((Numbering::Bullet, 1)) } else { numbering(&labels) };
        match kind {
            Some((numbering, start)) if items.len() >= 2 => {
                let delimiter = items[0].1.delimiter;
                let bbox = items.iter().filter_map(|(t, _)| t.source.first_surface().and_then(|s| t.source.bbox_on(s))).reduce(BBox::union);
                let surface = items[0].0.source.first_surface();
                let source = match (surface, bbox) {
                    (Some(s), Some(b)) => Source::on(s, b),
                    _ => items[0].0.source.clone(),
                };
                let items = items.into_iter().map(|(t, m)| vec![Block::Paragraph(without_marker(t, m.len))]).collect();
                out.push(Block::List(List { ordered: numbering != Numbering::Bullet, start, numbering, delimiter, items, source }));
            }
            _ => out.extend(items.into_iter().map(|(t, _)| Block::Paragraph(t))),
        }
    };
    for b in blocks {
        let Block::Paragraph(t) = &b else {
            flush(&mut run, &mut out);
            out.push(b);
            continue;
        };
        let Some(m) = marker(&t.text) else {
            flush(&mut run, &mut out);
            out.push(b);
            continue;
        };
        let same = run.last().is_some_and(|(p, pm)| {
            let aligned = match (left(p), left(t)) {
                (Some(a), Some(c)) => (a - c).abs() <= 3.0,
                _ => true,
            };
            aligned && pm.delimiter == m.delimiter && pm.label.is_none() == m.label.is_none() && p.source.first_surface() == t.source.first_surface()
        });
        if !same {
            flush(&mut run, &mut out);
        }
        let Block::Paragraph(t) = b else { unreachable!() };
        run.push((t, m));
    }
    flush(&mut run, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{CharFormat, ParagraphFormat};

    fn p(text: &str, x0: f32) -> Block {
        let b = BBox { x0, y0: 0.0, x1: 100.0, y1: 10.0 };
        Block::Paragraph(TextBlock::plain(text, "cuerpo", ParagraphFormat::default(), CharFormat::default(), Source::on(0, b)))
    }

    #[test]
    fn lettered_items_become_a_list_without_their_markers() {
        let out = group(vec![p("Texto", 50.0), p("a) Caja y bancos", 60.0), p("b) Inversiones", 60.0), p("Fin", 50.0)]);
        let [Block::Paragraph(_), Block::List(l), Block::Paragraph(_)] = &out[..] else { panic!("{out:#?}") };
        assert_eq!((l.numbering, l.delimiter, l.start, l.ordered), (Numbering::LowerAlpha, Delimiter::Paren, 1, true));
        let Block::Paragraph(first) = &l.items[0][0] else { panic!() };
        assert_eq!(first.text, "Caja y bancos");
        assert_eq!(first.runs[0].len, 13);
    }

    #[test]
    fn roman_and_decimal_and_bullets() {
        let out = group(vec![p("(i) uno", 50.0), p("(ii) dos", 50.0), p("(iii) tres", 50.0)]);
        assert!(matches!(&out[..], [Block::List(l)] if l.numbering == Numbering::LowerRoman && l.delimiter == Delimiter::Parens));
        let out = group(vec![p("3. tres", 50.0), p("4. cuatro", 50.0)]);
        assert!(matches!(&out[..], [Block::List(l)] if l.numbering == Numbering::Decimal && l.start == 3));
        let out = group(vec![p("• uno", 50.0), p("• dos", 50.0)]);
        assert!(matches!(&out[..], [Block::List(l)] if l.numbering == Numbering::Bullet && !l.ordered));
    }

    #[test]
    fn a_single_marker_or_a_broken_sequence_is_not_a_list() {
        assert!(matches!(&group(vec![p("1. Uno", 50.0), p("Texto", 50.0)])[..], [Block::Paragraph(_), Block::Paragraph(_)]));
        assert!(matches!(&group(vec![p("1. Uno", 50.0), p("3. Tres", 50.0)])[..], [Block::Paragraph(_), Block::Paragraph(_)]));
        assert!(marker("2026. Año").is_none(), "un año no es un número de ítem");
    }
}

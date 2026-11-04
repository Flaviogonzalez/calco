//! La hoja de estilos inferida de un documento que no la declara (un PDF).
//!
//! Los bloques de texto que se ven igual (la misma familia, tamaño, color, peso e inclinación
//! dominantes) comparten un estilo de párrafo; el que más texto ocupa es el raíz, "Cuerpo", y
//! los demás heredan de él. Los encabezados de un mismo nivel comparten el suyo, "Encabezado
//! N", aunque no se vean exactamente igual: el nivel es su papel. Cada tabla nombra un
//! estilo de tabla por el formato dominante de sus celdas. El formato de párrafo de un estilo
//! es el más común entre sus bloques: la alineación que más se repite y la mediana de cada
//! medida.

use ir::{Align, Block, CharFormat, Document, Furniture, Indent, ParagraphFormat, Style, StyleKind, StyleOrigin, TextBlock};
use std::collections::HashMap;

pub const ROOT: &str = "cuerpo";

#[derive(Debug, Clone, PartialEq)]
enum Key {
    Heading(u8),
    Char(CharFormat),
}

/// Cuánto texto lleva una clave, sus formatos de párrafo y sus formatos de carácter con lo
/// que ocupa cada uno.
type Tally = (Key, usize, Vec<ParagraphFormat>, Vec<(CharFormat, usize)>);

fn visible(t: &TextBlock) -> usize {
    t.text.chars().filter(|c| !c.is_whitespace()).count().max(1)
}

/// Visita cada bloque de texto del documento, con el nivel si es un encabezado.
fn each_text(blocks: &mut [Block], f: &mut dyn FnMut(&mut TextBlock, Option<u8>)) {
    for b in blocks {
        match b {
            Block::Paragraph(t) => f(t, None),
            Block::Heading(h) => f(&mut h.body, Some(h.level)),
            Block::List(l) => l.items.iter_mut().for_each(|i| each_text(i, f)),
            Block::Table(t) => {
                for r in t.head.iter_mut().chain(t.rows.iter_mut()).chain(t.foot.iter_mut()) {
                    for c in &mut r.cells {
                        each_text(&mut c.blocks, f);
                    }
                }
                each_text(&mut t.caption, f);
            }
            Block::Figure(fig) => each_text(&mut fig.caption, f),
            Block::Rule { .. } | Block::Gap { .. } => {}
        }
    }
}

fn each_table(blocks: &mut [Block], f: &mut dyn FnMut(&mut ir::Table)) {
    for b in blocks {
        match b {
            Block::Table(t) => {
                f(t);
                for r in t.head.iter_mut().chain(t.rows.iter_mut()).chain(t.foot.iter_mut()) {
                    for c in &mut r.cells {
                        each_table(&mut c.blocks, f);
                    }
                }
            }
            Block::List(l) => l.items.iter_mut().for_each(|i| each_table(i, f)),
            _ => {}
        }
    }
}

/// Todo lo que tiene bloques: el cuerpo, los encabezados y pies, las notas.
fn all_blocks(doc: &mut Document, f: &mut dyn FnMut(&mut [Block])) {
    f(&mut doc.blocks);
    for s in &mut doc.sections {
        for Furniture { blocks, .. } in s.headers.iter_mut().chain(s.footers.iter_mut()) {
            f(blocks);
        }
    }
    for n in &mut doc.notes {
        f(&mut n.blocks);
    }
}

fn key(t: &TextBlock, level: Option<u8>) -> Option<Key> {
    match level {
        Some(l) => Some(Key::Heading(l)),
        None => t.dominant().cloned().map(Key::Char),
    }
}

fn size_label(size: f32) -> String {
    if size.fract() == 0.0 { format!("{size:.0}") } else { format!("{size:.1}") }
}

/// `arial-9-negrita` y "Arial 9 pt negrita".
fn describe(f: &CharFormat) -> (String, String) {
    let mut words = vec![size_label(f.size)];
    let mut name = format!("{} {} pt", f.font, size_label(f.size));
    if f.bold {
        words.push("negrita".into());
        name.push_str(" negrita");
    }
    if f.italic {
        words.push("cursiva".into());
        name.push_str(" cursiva");
    }
    if f.color != "#000000" {
        words.push(f.color.trim_start_matches('#').to_lowercase());
        name.push_str(&format!(" {}", f.color));
    }
    let font: String = f.font.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let id = format!("{font}-{}", words.join("-").replace('.', "-"));
    (id, name)
}

/// El formato de párrafo más común: la alineación que más se repite y la mediana del resto.
fn common_format(formats: &[ParagraphFormat]) -> ParagraphFormat {
    if formats.is_empty() {
        return ParagraphFormat::default();
    }
    let mut counts: Vec<(Align, usize)> = Vec::new();
    for f in formats {
        match counts.iter_mut().find(|(a, _)| *a == f.align) {
            Some((_, n)) => *n += 1,
            None => counts.push((f.align, 1)),
        }
    }
    let align = counts.iter().max_by(|a, b| a.1.cmp(&b.1).then(std::cmp::Ordering::Greater)).map_or(Align::Left, |c| c.0);
    let median = |pick: fn(&ParagraphFormat) -> f32| {
        let mut v: Vec<f32> = formats.iter().map(pick).collect();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    ParagraphFormat {
        align,
        indent: Indent { left: median(|f| f.indent.left), right: median(|f| f.indent.right), first_line: median(|f| f.indent.first_line) },
        space_before: median(|f| f.space_before),
        space_after: median(|f| f.space_after),
        line_height: median(|f| f.line_height),
    }
}

/// Arma la hoja de estilos del documento y le pone su estilo a cada bloque de texto y cada
/// tabla.
pub fn infer(doc: &mut Document) {
    // Cuánto texto lleva cada clave, y sus formatos.
    let mut keys: Vec<Tally> = Vec::new();
    all_blocks(doc, &mut |blocks| {
        each_text(blocks, &mut |t, level| {
            let Some(k) = key(t, level) else { return };
            let n = visible(t);
            let dominant = t.dominant().cloned().unwrap_or_default();
            match keys.iter_mut().find(|e| e.0 == k) {
                Some(e) => {
                    e.1 += n;
                    e.2.push(t.format);
                    match e.3.iter_mut().find(|(c, _)| *c == dominant) {
                        Some((_, m)) => *m += n,
                        None => e.3.push((dominant, n)),
                    }
                }
                None => keys.push((k, n, vec![t.format], vec![(dominant, n)])),
            }
        })
    });
    let root_char = keys.iter().filter(|e| matches!(e.0, Key::Char(_))).max_by(|a, b| a.1.cmp(&b.1).then(std::cmp::Ordering::Greater)).and_then(|e| match &e.0 {
        Key::Char(c) => Some(c.clone()),
        Key::Heading(_) => None,
    });
    let root_char = root_char.unwrap_or_default();

    let mut styles: Vec<Style> = Vec::new();
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut by_key: Vec<(Key, String)> = Vec::new();
    let mut push = |styles: &mut Vec<Style>, id: String, name: String, kind, char: CharFormat, format| {
        let n = ids.entry(id.clone()).or_insert(0);
        *n += 1;
        let id = if *n > 1 { format!("{id}-{n}") } else { id };
        let based_on = (id != ROOT).then(|| ROOT.to_string());
        styles.push(Style { id: id.clone(), name, kind, based_on, origin: StyleOrigin::Inferred, format, char });
        id
    };
    let root_formats = keys.iter().find(|e| e.0 == Key::Char(root_char.clone())).map(|e| e.2.clone()).unwrap_or_default();
    let root = push(&mut styles, ROOT.into(), "Cuerpo".into(), StyleKind::Paragraph, root_char.clone(), common_format(&root_formats));
    by_key.push((Key::Char(root_char.clone()), root));
    // Encabezados por nivel, después los demás por cuánto texto llevan.
    let mut rest: Vec<&Tally> = keys.iter().filter(|e| e.0 != Key::Char(root_char.clone())).collect();
    rest.sort_by(|a, b| match (&a.0, &b.0) {
        (Key::Heading(x), Key::Heading(y)) => x.cmp(y),
        (Key::Heading(_), _) => std::cmp::Ordering::Less,
        (_, Key::Heading(_)) => std::cmp::Ordering::Greater,
        _ => b.1.cmp(&a.1),
    });
    for (k, _, formats, chars) in rest {
        let char = chars.iter().max_by(|a, b| a.1.cmp(&b.1).then(std::cmp::Ordering::Greater)).map(|c| c.0.clone()).unwrap_or_default();
        let (id, name) = match k {
            Key::Heading(l) => (format!("encabezado-{l}"), format!("Encabezado {l}")),
            Key::Char(c) => describe(c),
        };
        let id = push(&mut styles, id, name, StyleKind::Paragraph, char, common_format(formats));
        by_key.push((k.clone(), id));
    }
    let style_of = |k: &Key| by_key.iter().find(|(kk, _)| kk == k).map(|(_, id)| id.clone()).unwrap_or_else(|| ROOT.to_string());
    all_blocks(doc, &mut |blocks| {
        each_text(blocks, &mut |t, level| {
            t.style = key(t, level).map_or_else(|| ROOT.to_string(), |k| style_of(&k));
        })
    });

    // Tablas: por el formato dominante de sus celdas.
    let mut tables: Vec<(CharFormat, String)> = Vec::new();
    all_blocks(doc, &mut |blocks| {
        each_table(blocks, &mut |t| {
            let mut counts: Vec<(CharFormat, usize)> = Vec::new();
            for c in t.all_rows().flat_map(|r| &r.cells) {
                for tb in c.blocks.iter().filter_map(Block::text_block) {
                    if let Some(d) = tb.dominant() {
                        match counts.iter_mut().find(|(f, _)| f == d) {
                            Some((_, n)) => *n += visible(tb),
                            None => counts.push((d.clone(), visible(tb))),
                        }
                    }
                }
            }
            let char = counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(std::cmp::Ordering::Greater)).map_or_else(|| root_char.clone(), |c| c.0);
            let id = match tables.iter().find(|(c, _)| *c == char) {
                Some((_, id)) => id.clone(),
                None => {
                    let (id, name) = describe(&char);
                    let id = push(&mut styles, format!("tabla-{id}"), format!("Tabla {name}"), StyleKind::Table, char.clone(), ParagraphFormat::default());
                    tables.push((char, id.clone()));
                    id
                }
            };
            t.style = id;
        })
    });
    doc.styles = styles;
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{Hash, Heading, Source};

    fn p(text: &str, char: CharFormat) -> Block {
        Block::Paragraph(TextBlock::plain(text, "", ParagraphFormat::default(), char, Source::element(0)))
    }

    #[test]
    fn the_most_used_look_is_the_root_and_headings_share_by_level() {
        let body = CharFormat { font: "Arial".into(), size: 9.0, ..Default::default() };
        let small = CharFormat { size: 7.0, ..body.clone() };
        let h = |text: &str, size| Block::Heading(Heading { level: 1, body: TextBlock::plain(text, "", ParagraphFormat::default(), CharFormat { bold: true, size, ..body.clone() }, Source::element(0)) });
        let mut d = Document::new(Hash::of(b"x"), None);
        d.blocks = vec![h("Nota 1", 11.0), p("Texto largo del cuerpo del documento", body.clone()), p("chico", small), h("Nota 2", 11.5)];
        infer(&mut d);
        let ids: Vec<&str> = d.styles.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["cuerpo", "encabezado-1", "arial-7"]);
        assert_eq!(d.styles[1].based_on.as_deref(), Some("cuerpo"));
        let styles: Vec<&str> = d.blocks.iter().filter_map(|b| b.text_block()).map(|t| t.style.as_str()).collect();
        assert_eq!(styles, ["encabezado-1", "cuerpo", "arial-7", "encabezado-1"]);
        assert_eq!(d.check(), Vec::<String>::new());
    }
}

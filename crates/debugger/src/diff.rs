//! Qué cambia entre dos lecturas de una hoja, bloque por bloque: para entender un empate o
//! comparar estrategias. Solo lo que difiere, del cambio más grueso al más fino.

use ir::{Block, Table};
use serde::Serialize;
use std::fmt;

/// Una diferencia entre dos lecturas.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Diff {
    /// `blocks` (cantidad o tipo de bloques), `text`, `columns`, `widths`, `aligns`, `head`,
    /// `rows`, `cells`, `format` (formato de filas o párrafos), `other`.
    pub kind: &'static str,
    /// El bloque (índice en la primera lectura).
    pub at: usize,
    pub detail: String,
}

impl fmt::Display for Diff {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "bloque {} {}: {}", self.at, self.kind, self.detail)
    }
}

fn kind(b: &Block) -> &'static str {
    match b {
        Block::Paragraph(_) => "párrafo",
        Block::Heading(_) => "encabezado",
        Block::List(_) => "lista",
        Block::Table(_) => "tabla",
        Block::Figure(_) => "figura",
        Block::Rule { .. } => "raya",
        Block::Gap { .. } => "hueco",
    }
}

fn short(t: &str) -> String {
    let s: String = t.chars().take(40).collect();
    if t.chars().count() > 40 { format!("{s}…") } else { s }
}

/// Las diferencias entre dos listas de bloques. Si cambia la cantidad o el tipo de bloques,
/// eso es lo que se informa (con los primeros que no coinciden); si no, bloque por bloque.
pub fn blocks(a: &[Block], b: &[Block]) -> Vec<Diff> {
    let kinds = |bs: &[Block]| bs.iter().map(kind).collect::<Vec<_>>();
    if a.len() != b.len() || kinds(a) != kinds(b) {
        let first = (0..a.len().max(b.len())).find(|&k| a.get(k).map(kind) != b.get(k).map(kind)).unwrap_or(0);
        let describe = |bs: &[Block]| bs.iter().skip(first).take(3).map(|x| format!("{} {:?}", kind(x), short(&text(x)))).collect::<Vec<_>>().join(", ");
        return vec![Diff { kind: "blocks", at: first, detail: format!("{} contra {} bloques; desde el {first}: [{}] contra [{}]", a.len(), b.len(), describe(a), describe(b)) }];
    }
    let mut out = Vec::new();
    for (k, (x, y)) in a.iter().zip(b).enumerate() {
        if x == y {
            continue;
        }
        match (x, y) {
            (Block::Table(s), Block::Table(t)) => out.extend(tables(k, s, t)),
            _ if text(x) != text(y) => out.push(Diff { kind: "text", at: k, detail: format!("{:?} contra {:?}", short(&text(x)), short(&text(y))) }),
            (Block::Paragraph(s), Block::Paragraph(t)) if s.format != t.format => out.push(Diff { kind: "format", at: k, detail: format!("{:?} contra {:?}", s.format, t.format) }),
            (Block::Heading(s), Block::Heading(t)) if s.body.format != t.body.format => out.push(Diff { kind: "format", at: k, detail: format!("{:?} contra {:?}", s.body.format, t.body.format) }),
            _ => out.push(Diff { kind: "other", at: k, detail: format!("{} con el mismo texto y otro detalle (procedencia, tramos)", kind(x)) }),
        }
    }
    out
}

fn text(b: &Block) -> String {
    match b {
        Block::Table(t) => t.head.iter().chain(&t.rows).flat_map(|r| r.cells.iter().map(|c| c.text.as_str())).collect::<Vec<_>>().join(" | "),
        _ => b.text_block().map(|t| t.text.clone()).unwrap_or_default(),
    }
}

fn tables(k: usize, s: &Table, t: &Table) -> Vec<Diff> {
    let mut out = Vec::new();
    let d = |kind, detail: String| Diff { kind, at: k, detail };
    if s.columns.len() != t.columns.len() {
        out.push(d("columns", format!("{} contra {} columnas", s.columns.len(), t.columns.len())));
    } else {
        let widths = |x: &Table| x.columns.iter().map(|c| format!("{:.2}", c.width)).collect::<Vec<_>>().join(" ");
        if widths(s) != widths(t) {
            out.push(d("widths", format!("[{}] contra [{}]", widths(s), widths(t))));
        }
        let aligns = |x: &Table| x.columns.iter().map(|c| format!("{:?}", c.align)).collect::<Vec<_>>().join(" ");
        if aligns(s) != aligns(t) {
            out.push(d("aligns", format!("[{}] contra [{}]", aligns(s), aligns(t))));
        }
    }
    if s.head.len() != t.head.len() {
        out.push(d("head", format!("{} contra {} filas de cabecera", s.head.len(), t.head.len())));
    }
    if s.rows.len() != t.rows.len() {
        out.push(d("rows", format!("{} contra {} filas de datos", s.rows.len(), t.rows.len())));
    }
    let cells = |x: &Table| x.head.iter().chain(&x.rows).map(|r| r.cells.iter().map(|c| (c.col, c.col_span, c.text.clone())).collect::<Vec<_>>()).collect::<Vec<_>>();
    let (cs, ct) = (cells(s), cells(t));
    if cs != ct {
        let first = (0..cs.len().max(ct.len())).find(|&r| cs.get(r) != ct.get(r)).unwrap_or(0);
        let row = |c: Option<&Vec<(u32, u32, String)>>| c.map_or("—".into(), |c| c.iter().map(|(col, span, t)| format!("{col}{}:{}", if *span > 1 { format!("×{span}") } else { String::new() }, short(t))).collect::<Vec<_>>().join(" | "));
        out.push(d("cells", format!("fila {first}: [{}] contra [{}]", row(cs.get(first)), row(ct.get(first)))));
    }
    let formats = |x: &Table| x.rows.iter().map(|r| r.format).collect::<Vec<_>>();
    if out.is_empty() && formats(s) != formats(t) {
        let first = (0..s.rows.len()).find(|&r| s.rows[r].format != t.rows[r].format).unwrap_or(0);
        out.push(d("format", format!("fila {first}: {:?} contra {:?}", s.rows[first].format, t.rows[first].format)));
    }
    if out.is_empty() && s.rules_below != t.rules_below {
        out.push(d("format", format!("rayas debajo: {} contra {}", s.rules_below, t.rules_below)));
    }
    if out.is_empty() {
        out.push(d("other", "misma forma y celdas; cambia otro detalle (estilo, procedencia, relleno)".into()));
    }
    out
}

//! El AST de Pandoc (`pandoc-types` 1.23, en JSON) → el frontend v4.
//!
//! Cada constructor tiene su traducción, y lo que el contrato deja afuera a propósito no se
//! pierde: su texto sigue en el flujo.
//!
//! | Pandoc | v4 |
//! | --- | --- |
//! | `Para`, `Plain` | `paragraph` |
//! | `Header` | `heading` (más de 6 niveles quedan en 6) |
//! | `BulletList`, `OrderedList` | `list`, con numeración y delimitador |
//! | `Table` | `table`: columnas, cabecera, cuerpos (en uno solo) y pie, con `col` |
//! | `Figure` | `figure` con su leyenda |
//! | `HorizontalRule` | `rule` |
//! | `Note` | una nota en `notes` y un tramo `note` con su número |
//! | `Strong`, `Emph`, `Underline`, `Strikeout`, `Superscript`, `Subscript`, `SmallCaps`, `Link` | el formato del tramo |
//! | `BlockQuote`, `Div`, `DefinitionList`, `LineBlock`, `CodeBlock` | sus bloques o su texto, sin contenedor |
//! | `Span`, `Cite`, `Quoted`, `Code`, `Math`, `Image` | su texto (`Quoted` con comillas) |
//! | `RawBlock`, `RawInline` | nada: atan el documento a un formato |
//!
//! Pandoc no trae apariencia: el formato de carácter es el del estilo de cuerpo, y la hoja
//! tiene un estilo por papel (cuerpo, encabezados, tabla).

use ir::{Align, Block, Caps, Cell, CharFormat, Column, Delimiter, Document, Figure, Heading, List, Meta, Note, NotePlace, Numbering, ParagraphFormat, Row, RowFormat, Run, Script, Source, Style, StyleKind, StyleOrigin, Table, Text, TextBlock, merge_runs};
use serde_json::Value as J;

pub const BODY: &str = "cuerpo";
const TABLE: &str = "tabla";

/// Lo que se arma al recorrer: las notas y la procedencia de cada bloque.
struct Walk {
    notes: Vec<Note>,
    /// El índice del bloque de primer nivel que se está traduciendo.
    index: u32,
}

fn tag(v: &J) -> &str {
    v.get("t").and_then(J::as_str).unwrap_or("")
}

fn c(v: &J) -> &J {
    v.get("c").unwrap_or(&J::Null)
}

fn arr(v: &J) -> &[J] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn base() -> CharFormat {
    CharFormat::default()
}

/// Texto con un tramo por carácter, antes de juntar los iguales.
#[derive(Default)]
struct Chars {
    chars: Vec<(char, Run)>,
}

impl Chars {
    fn push(&mut self, s: &str, run: &Run) {
        self.chars.extend(s.chars().map(|ch| (ch, Run { len: 1, ..run.clone() })));
    }

    /// Espacios seguidos en uno, sin espacios en los bordes ni junto a un salto de línea.
    fn finish(self) -> (String, Vec<Run>) {
        let mut kept: Vec<(char, Run)> = Vec::with_capacity(self.chars.len());
        for (ch, r) in self.chars {
            let ch = if ch.is_whitespace() && ch != '\n' { ' ' } else { ch };
            let prev = kept.last().map(|p| p.0);
            if ch == ' ' && (prev.is_none() || prev == Some(' ') || prev == Some('\n')) {
                continue;
            }
            if ch == '\n' && prev == Some(' ') {
                kept.pop();
            }
            kept.push((ch, r));
        }
        while kept.last().is_some_and(|p| p.0 == ' ' || p.0 == '\n') {
            kept.pop();
        }
        let text = kept.iter().map(|p| p.0).collect();
        (text, merge_runs(kept.into_iter().map(|p| p.1).collect()))
    }
}

impl Walk {
    fn source(&self) -> Source {
        Source::element(self.index)
    }

    fn inlines(&mut self, xs: &[J], run: &Run, out: &mut Chars) {
        for x in xs {
            self.inline(x, run, out);
        }
    }

    fn inline(&mut self, x: &J, run: &Run, out: &mut Chars) {
        let with = |f: &dyn Fn(&mut Run)| {
            let mut r = run.clone();
            f(&mut r);
            r
        };
        match tag(x) {
            "Str" => out.push(c(x).as_str().unwrap_or(""), run),
            "Space" | "SoftBreak" => out.push(" ", run),
            "LineBreak" => out.push("\n", run),
            "Emph" => self.inlines(arr(c(x)), &with(&|r| r.format.italic = true), out),
            "Strong" => self.inlines(arr(c(x)), &with(&|r| r.format.bold = true), out),
            "Underline" => self.inlines(arr(c(x)), &with(&|r| r.format.underline = true), out),
            "Strikeout" => self.inlines(arr(c(x)), &with(&|r| r.format.strike = true), out),
            "Superscript" => self.inlines(arr(c(x)), &with(&|r| r.format.script = Script::Super), out),
            "Subscript" => self.inlines(arr(c(x)), &with(&|r| r.format.script = Script::Sub), out),
            "SmallCaps" => self.inlines(arr(c(x)), &with(&|r| r.format.caps = Caps::Small), out),
            "Span" => self.inlines(arr(&c(x)[1]), run, out),
            "Cite" => self.inlines(arr(&c(x)[1]), run, out),
            "Quoted" => {
                let (open, close) = if tag(&c(x)[0]) == "SingleQuote" { ("‘", "’") } else { ("“", "”") };
                out.push(open, run);
                self.inlines(arr(&c(x)[1]), run, out);
                out.push(close, run);
            }
            "Code" => out.push(c(x)[1].as_str().unwrap_or(""), &with(&|r| r.format.font = "Courier New".into())),
            "Math" => out.push(c(x)[1].as_str().unwrap_or(""), run),
            "Link" => {
                let url = c(x)[2][0].as_str().unwrap_or("").to_string();
                // Un vínculo interno (`#seccion`) va a un marcador, que el contrato no tiene.
                let link = (!url.starts_with('#') && !url.is_empty()).then_some(url);
                self.inlines(arr(&c(x)[1]), &Run { link: link.or(run.link.clone()), ..run.clone() }, out);
            }
            "Image" => self.inlines(arr(&c(x)[1]), run, out),
            "Note" => {
                let n = self.notes.len() + 1;
                let id = format!("n{n}");
                let blocks = self.blocks(arr(c(x)));
                self.notes.push(Note { id: id.clone(), place: NotePlace::Foot, blocks, source: self.source() });
                out.push(&n.to_string(), &Run { note: Some(id), format: CharFormat { script: Script::Super, ..run.format.clone() }, ..run.clone() });
            }
            // `RawInline` y lo que no se conoce.
            _ => {}
        }
    }

    fn text(&mut self, xs: &[J], style: &str, format: CharFormat) -> TextBlock {
        let mut chars = Chars::default();
        self.inlines(xs, &Run::new(1, format), &mut chars);
        let (text, runs) = chars.finish();
        TextBlock { text, runs, style: style.into(), format: ParagraphFormat::default(), angle: None, confidence: None, source: self.source() }
    }

    fn para(&mut self, xs: &[J], out: &mut Vec<Block>) {
        let t = self.text(xs, BODY, base());
        if !t.text.is_empty() {
            out.push(Block::Paragraph(t));
        }
    }

    fn blocks(&mut self, xs: &[J]) -> Vec<Block> {
        let mut out = Vec::new();
        for x in xs {
            self.block(x, &mut out);
        }
        out
    }

    fn block(&mut self, x: &J, out: &mut Vec<Block>) {
        let v = c(x);
        match tag(x) {
            "Para" | "Plain" => self.para(arr(v), out),
            "Header" => {
                let level = v[0].as_u64().unwrap_or(1).clamp(1, 9) as u8;
                let style = format!("encabezado-{}", level.min(ir::MAX_LEVEL));
                let t = self.text(arr(&v[2]), &style, CharFormat { bold: true, ..base() });
                if !t.text.is_empty() {
                    out.push(Block::Heading(Heading { level, body: t }));
                }
            }
            "BulletList" => {
                let items = arr(v).iter().map(|i| self.blocks(arr(i))).collect();
                out.push(Block::List(List { ordered: false, start: 1, numbering: Numbering::Bullet, delimiter: Delimiter::None, items, source: self.source() }));
            }
            "OrderedList" => {
                let attrs = &v[0];
                let numbering = match tag(&attrs[1]) {
                    "LowerAlpha" => Numbering::LowerAlpha,
                    "UpperAlpha" => Numbering::UpperAlpha,
                    "LowerRoman" => Numbering::LowerRoman,
                    "UpperRoman" => Numbering::UpperRoman,
                    _ => Numbering::Decimal,
                };
                let delimiter = match tag(&attrs[2]) {
                    "OneParen" => Delimiter::Paren,
                    "TwoParens" => Delimiter::Parens,
                    _ => Delimiter::Period,
                };
                let start = attrs[0].as_u64().unwrap_or(1) as u32;
                let items = arr(&v[1]).iter().map(|i| self.blocks(arr(i))).collect();
                out.push(Block::List(List { ordered: true, start, numbering, delimiter, items, source: self.source() }));
            }
            "HorizontalRule" => out.push(Block::Rule { source: self.source() }),
            "Table" => out.push(Block::Table(self.table(v))),
            "Figure" => {
                let caption = self.blocks(arr(&v[1][1]));
                // El contenido de una figura de Pandoc es una imagen (una URL): su texto
                // alternativo queda como leyenda si no hay otra.
                let content = self.blocks(arr(&v[2]));
                let caption = if caption.is_empty() { content } else { caption };
                out.push(Block::Figure(Figure { image: None, caption, source: self.source() }));
            }
            "BlockQuote" => out.extend(self.blocks(arr(v))),
            "Div" => out.extend(self.blocks(arr(&v[1]))),
            "LineBlock" => {
                let mut lines: Vec<J> = Vec::new();
                for (i, l) in arr(v).iter().enumerate() {
                    if i > 0 {
                        lines.push(serde_json::json!({"t": "LineBreak"}));
                    }
                    lines.extend(arr(l).iter().cloned());
                }
                self.para(&lines, out);
            }
            "CodeBlock" => {
                let code = v[1].as_str().unwrap_or("");
                let mut chars = Chars::default();
                chars.push(code, &Run::new(1, CharFormat { font: "Courier New".into(), ..base() }));
                let (text, runs) = chars.finish();
                if !text.is_empty() {
                    out.push(Block::Paragraph(TextBlock { text, runs, style: BODY.into(), format: ParagraphFormat::default(), angle: None, confidence: None, source: self.source() }));
                }
            }
            "DefinitionList" => {
                for d in arr(v) {
                    let term = self.text(arr(&d[0]), BODY, CharFormat { bold: true, ..base() });
                    if !term.text.is_empty() {
                        out.push(Block::Paragraph(term));
                    }
                    for def in arr(&d[1]) {
                        out.extend(self.blocks(arr(def)));
                    }
                }
            }
            // `RawBlock` y lo que no se conoce.
            _ => {}
        }
    }

    fn cell(&mut self, cell: &J) -> Cell {
        // [Attr, Alignment, RowSpan, ColSpan, [Block]]. `AlignDefault` toma después la de su
        // columna.
        let blocks = self.blocks(arr(&cell[4]));
        let mut c = Cell::new(0, align(&cell[1]).unwrap_or(Align::Left), blocks);
        c.row_span = cell[2].as_u64().unwrap_or(1).max(1) as u32;
        c.col_span = cell[3].as_u64().unwrap_or(1).max(1) as u32;
        c
    }

    fn rows(&mut self, rows: &[J]) -> Vec<Row> {
        rows.iter().map(|r| Row { format: RowFormat::default(), cells: arr(&r[1]).iter().map(|c| self.cell(c)).collect() }).collect()
    }

    fn table(&mut self, v: &J) -> Table {
        // [Attr, Caption, [ColSpec], TableHead, [TableBody], TableFoot]
        let specs = arr(&v[2]);
        let n = specs.len().max(1);
        let columns: Vec<Column> = specs
            .iter()
            .map(|s| {
                let width = if tag(&s[1]) == "ColWidth" { s[1]["c"].as_f64().unwrap_or(0.0) as f32 } else { 1.0 / n as f32 };
                Column { align: align(&s[0]).unwrap_or(Align::Left), width: (width * 1000.0).round() / 1000.0 }
            })
            .collect();
        let caption = self.blocks(arr(&v[1][1]));
        let head = self.rows(arr(&v[3][1]));
        let mut rows = Vec::new();
        let mut label_columns = 0;
        for (k, body) in arr(&v[4]).iter().enumerate() {
            // [Attr, RowHeadColumns, [Row] (cabecera intermedia), [Row]]
            if k == 0 {
                label_columns = body[1].as_u64().unwrap_or(0) as u32;
            }
            rows.extend(self.rows(arr(&body[2])));
            rows.extend(self.rows(arr(&body[3])));
        }
        let foot = self.rows(arr(&v[5][1]));
        let mut t = Table { style: TABLE.into(), columns, label_columns, head, rows, foot, caption, rules_below: 0, source: self.source() };
        // Una celda sin alineación propia lleva la de su columna.
        let ncols = t.columns.len() as u32;
        let mut all: Vec<&mut Row> = t.head.iter_mut().chain(t.rows.iter_mut()).chain(t.foot.iter_mut()).collect();
        ir::assign_columns(&mut all, ncols);
        let aligns: Vec<Align> = t.columns.iter().map(|c| c.align).collect();
        for r in t.head.iter_mut().chain(t.rows.iter_mut()).chain(t.foot.iter_mut()) {
            for cell in &mut r.cells {
                if cell.align == Align::Left
                    && let Some(&a) = aligns.get(cell.col as usize)
                {
                    cell.align = a;
                }
            }
        }
        t
    }
}

/// `AlignDefault` es "la del formato": `None`.
fn align(v: &J) -> Option<Align> {
    match tag(v) {
        "AlignLeft" => Some(Align::Left),
        "AlignRight" => Some(Align::Right),
        "AlignCenter" => Some(Align::Center),
        _ => None,
    }
}

/// Un valor de `meta` como texto plano.
fn meta_string(v: &J, w: &mut Walk) -> Option<String> {
    match tag(v) {
        "MetaString" => c(v).as_str().map(String::from),
        "MetaInlines" => Some(w.text(arr(c(v)), BODY, base()).text),
        "MetaBlocks" => Some(ir::plain(&w.blocks(arr(c(v))))),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

fn meta_list(v: &J, w: &mut Walk) -> Vec<String> {
    match tag(v) {
        "MetaList" => arr(c(v)).iter().filter_map(|x| meta_string(x, w)).collect(),
        _ => meta_string(v, w).into_iter().collect(),
    }
}

fn meta_text(v: &J, w: &mut Walk) -> Option<Text> {
    let t = match tag(v) {
        "MetaInlines" => w.text(arr(c(v)), BODY, base()),
        "MetaString" => TextBlock::plain(c(v).as_str()?, BODY, ParagraphFormat::default(), base(), Source { regions: vec![] }),
        _ => return None,
    };
    (!t.text.is_empty()).then(|| Text { text: t.text, runs: t.runs, source: Source { regions: vec![] } })
}

/// El documento de Pandoc `json` (con `pandoc-api-version`, `meta` y `blocks`).
pub fn document(json: &J, origin: ir::Hash) -> Result<Document, String> {
    let version = arr(&json["pandoc-api-version"]);
    if version.first().and_then(J::as_u64) != Some(1) || version.get(1).and_then(J::as_u64).is_none_or(|m| m < 17) {
        return Err(format!("pandoc-api-version {version:?}: se lee desde 1.17"));
    }
    let mut w = Walk { notes: vec![], index: 0 };
    let mut blocks = Vec::new();
    for (i, b) in arr(&json["blocks"]).iter().enumerate() {
        w.index = i as u32;
        w.block(b, &mut blocks);
    }
    let meta = &json["meta"];
    let mut m = Meta::default();
    w.index = 0;
    m.title = meta.get("title").and_then(|v| meta_text(v, &mut w));
    m.subtitle = meta.get("subtitle").and_then(|v| meta_text(v, &mut w));
    m.authors = meta.get("author").map(|v| meta_list(v, &mut w)).unwrap_or_default();
    m.date = meta.get("date").and_then(|v| meta_string(v, &mut w));
    m.subject = meta.get("subject").and_then(|v| meta_string(v, &mut w));
    m.keywords = meta.get("keywords").map(|v| meta_list(v, &mut w)).unwrap_or_default();

    let mut doc = Document::new(origin, None);
    doc.meta = m;
    // Los niveles que pasan de 6 los acota el host, como en cualquier formato.
    doc.blocks = blocks;
    doc.notes = w.notes;
    let style = |id: &str, name: &str, kind, based_on: Option<&str>, char| Style { id: id.into(), name: name.into(), kind, based_on: based_on.map(String::from), origin: StyleOrigin::Inferred, format: ParagraphFormat::default(), char };
    doc.styles = vec![style(BODY, "Cuerpo", StyleKind::Paragraph, None, base()), style(TABLE, "Tabla", StyleKind::Table, Some(BODY), base())];
    doc.styles.extend((1..=ir::MAX_LEVEL).map(|l| style(&format!("encabezado-{l}"), &format!("Encabezado {l}"), StyleKind::Paragraph, Some(BODY), CharFormat { bold: true, ..base() })));
    Ok(doc)
}

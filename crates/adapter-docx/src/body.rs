//! Las partes con contenido (`document.xml`, encabezados, pies, notas): cada párrafo y cada
//! tabla, en orden, como bloques.
//!
//! Lo que Word declara se traduce tal cual: el estilo dice si un párrafo es título,
//! subtítulo o encabezado (y de qué nivel), la numeración dice si es un ítem de lista, y una
//! tabla ya tiene su grilla, sus celdas combinadas y sus filas de cabecera. El formato de
//! cada tramo sale de apilar los valores por defecto, el estilo del párrafo, el estilo de
//! carácter y el formato directo ([`crate::styles`]).

use crate::numbering::{Level, Lists};
use crate::styles::{ParaProps, RunProps, Styles, toggle};
use crate::xml::El;
use ir::{Align, Block, Cell, CharFormat, Column, Figure, Hash, Heading, List, NotePlace, Row, RowFormat, Run, Script, Source, Table, TextBlock, VAlign, merge_runs};
use ir::Role;
use std::cell::RefCell;
use std::collections::HashMap;

/// Una llamada a una nota desde el texto: dónde está la nota y con qué `id` va al contrato.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub place: NotePlace,
    /// El `w:id` en `footnotes.xml` o `endnotes.xml`.
    pub xml_id: String,
    pub id: String,
}

/// Lo que comparte el recorrido de una parte.
pub struct Ctx<'a> {
    pub styles: &'a Styles,
    pub lists: &'a Lists,
    /// `r:id` → destino, de las relaciones de la parte.
    pub rels: &'a HashMap<String, String>,
    /// Destino de una imagen (`media/image1.png`) → su hash en el store.
    pub media: &'a HashMap<String, Hash>,
    /// Las llamadas a notas, en el orden en que aparecen.
    pub calls: &'a RefCell<Vec<Call>>,
}

/// Un elemento del cuerpo antes de agrupar listas y leyendas.
enum Item {
    Block(Block),
    /// Un párrafo numerado: su nivel en la lista, cómo se numera y su `numId`.
    Numbered { num_id: String, ilvl: u8, level: Level, text: TextBlock },
    Caption(TextBlock),
}

/// Los bloques de un contenedor (el cuerpo, una celda, un encabezado, una nota). `index`
/// numera la procedencia: el elemento del cuerpo del que sale cada bloque.
pub fn blocks(container: &El, ctx: &Ctx, index: &mut dyn FnMut() -> u32) -> Vec<Block> {
    let mut items = Vec::new();
    walk(container, ctx, index, &mut items, &mut |_, _| {});
    group(items)
}

/// Los bloques del cuerpo y, por cada `sectPr` de un párrafo, el índice del último elemento de
/// esa sección; el último `sectPr` (el del cuerpo) va aparte.
pub fn body(body: &El, ctx: &Ctx) -> (Vec<Block>, Vec<(u32, El)>) {
    let mut n = 0;
    let mut next = || {
        n += 1;
        n - 1
    };
    let mut items = Vec::new();
    let mut breaks: Vec<(u32, El)> = Vec::new();
    walk(body, ctx, &mut next, &mut items, &mut |index, sect| breaks.push((index, sect.clone())));
    (group(items), breaks)
}

fn walk(container: &El, ctx: &Ctx, index: &mut dyn FnMut() -> u32, out: &mut Vec<Item>, on_section: &mut dyn FnMut(u32, &El)) {
    for e in container.els() {
        match e.name.as_str() {
            "p" => {
                let i = index();
                paragraph(e, ctx, Source::element(i), out);
                if let Some(sect) = e.child("pPr").and_then(|p| p.child("sectPr")) {
                    on_section(i, sect);
                }
            }
            "tbl" => {
                let i = index();
                out.push(Item::Block(Block::Table(table(e, ctx, i))));
            }
            // Controles de contenido y marcas: su contenido sigue en el flujo.
            "sdt" => {
                if let Some(c) = e.child("sdtContent") {
                    walk(c, ctx, index, out, on_section);
                }
            }
            "customXml" | "ins" | "moveTo" => walk(e, ctx, index, out, on_section),
            _ => {}
        }
    }
}

/// Lo que se junta de los tramos de un párrafo: cada carácter con su tramo.
#[derive(Default)]
struct Chars {
    chars: Vec<(char, usize)>,
    runs: Vec<Run>,
    figures: Vec<Option<Hash>>,
}

impl Chars {
    fn push(&mut self, text: &str, run: Run) {
        if text.is_empty() {
            return;
        }
        let k = self.runs.len();
        self.runs.push(run);
        self.chars.extend(text.chars().map(|c| (c, k)));
    }

    /// Los espacios seguidos quedan en uno, sin espacios en los bordes ni alrededor de un
    /// salto de línea; después, los tramos de lo que quedó.
    fn finish(self) -> (String, Vec<Run>) {
        let mut kept: Vec<(char, usize)> = Vec::with_capacity(self.chars.len());
        for (c, k) in self.chars {
            let c = if c == '\t' || (c.is_whitespace() && c != '\n') { ' ' } else { c };
            let prev = kept.last().map(|p| p.0);
            if c == ' ' && (prev.is_none() || prev == Some(' ') || prev == Some('\n')) {
                continue;
            }
            if c == '\n' && prev == Some(' ') {
                kept.pop();
            }
            if c == '\n' && (prev.is_none() || prev == Some('\n')) {
                continue;
            }
            kept.push((c, k));
        }
        while kept.last().is_some_and(|p| p.0 == ' ' || p.0 == '\n') {
            kept.pop();
        }
        let text: String = kept.iter().map(|p| p.0).collect();
        let mut runs: Vec<Run> = Vec::new();
        let mut last: Option<usize> = None;
        for (_, k) in &kept {
            if last == Some(*k) {
                runs.last_mut().unwrap().len += 1;
            } else {
                runs.push(Run { len: 1, ..self.runs[*k].clone() });
                last = Some(*k);
            }
        }
        (text, merge_runs(runs))
    }
}

/// El destino de una imagen dentro de un `w:drawing` o un `w:pict`.
fn image(e: &El, ctx: &Ctx) -> Option<Hash> {
    let mut blips = Vec::new();
    e.find_all("blip", &mut blips);
    let mut imagedata = Vec::new();
    e.find_all("imagedata", &mut imagedata);
    let id = blips.first().and_then(|b| b.attr("embed")).or_else(|| imagedata.first().and_then(|i| i.attr("id")))?;
    ctx.media.get(ctx.rels.get(id)?).copied()
}

fn collect(e: &El, ctx: &Ctx, layer: &RunProps, link: Option<&str>, out: &mut Chars) {
    for c in e.els() {
        match c.name.as_str() {
            "r" => run(c, ctx, layer, link, out),
            "hyperlink" => {
                // Solo los vínculos a afuera: los internos van a marcadores, que no entran.
                let target = c.attr("id").and_then(|id| ctx.rels.get(id)).map(String::as_str).filter(|t| t.contains(':'));
                collect(c, ctx, layer, target.or(link), out);
            }
            "del" | "moveFrom" | "pPr" | "bookmarkStart" | "bookmarkEnd" | "proofErr" => {}
            _ => collect(c, ctx, layer, link, out),
        }
    }
}

fn run(r: &El, ctx: &Ctx, layer: &RunProps, link: Option<&str>, out: &mut Chars) {
    let props = RunProps::parse(r.child("rPr"));
    let format = ctx.styles.run_format(layer, &props);
    let style = props.style.clone().filter(|s| ctx.styles.exists(s));
    let base = Run { style, link: link.map(String::from), ..Run::new(0, format.clone()) };
    for c in r.els() {
        match c.name.as_str() {
            "t" => out.push(&c.text(), base.clone()),
            "tab" | "ptab" => out.push(" ", base.clone()),
            "br" if !matches!(c.attr("type"), Some("page" | "column")) => out.push("\n", base.clone()),
            "cr" => out.push("\n", base.clone()),
            "noBreakHyphen" => out.push("-", base.clone()),
            "sym" => {
                if let Some(ch) = c.attr("char").and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32) {
                    // Los símbolos de Wingdings van al área privada (F0xx): se quedan tal cual.
                    out.push(&ch.to_string(), base.clone());
                }
            }
            "drawing" | "pict" | "object" => out.figures.push(image(c, ctx)),
            "footnoteReference" | "endnoteReference" => {
                let Some(xml_id) = c.attr("id") else { continue };
                let place = if c.name == "footnoteReference" { NotePlace::Foot } else { NotePlace::End };
                let mut calls = ctx.calls.borrow_mut();
                let n = calls.iter().filter(|k| k.place == place).count() + 1;
                let id = format!("{}{n}", if place == NotePlace::Foot { "n" } else { "e" });
                calls.push(Call { place, xml_id: xml_id.into(), id: id.clone() });
                let mark = if place == NotePlace::Foot { n.to_string() } else { roman(n) };
                let format = CharFormat { script: Script::Super, ..format.clone() };
                out.push(&mark, Run { note: Some(id), format, ..base.clone() });
            }
            _ => {}
        }
    }
}

/// Las notas al final se numeran con romanos en minúscula, como en Word.
fn roman(mut n: usize) -> String {
    let table = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    let mut s = String::new();
    for (v, r) in table {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

fn paragraph(p: &El, ctx: &Ctx, source: Source, out: &mut Vec<Item>) {
    let ppr = p.child("pPr");
    let style = ctx.styles.paragraph_style(ppr.and_then(|x| x.child("pStyle")).and_then(|s| s.attr("val")));
    let (mut para, layer) = ctx.styles.paragraph_layers(&style);
    let direct = ParaProps::parse(ppr);
    para.overlay(&direct);
    // El formato de carácter de la marca de párrafo (`pPr/rPr`) no toca el texto.
    let mut chars = Chars::default();
    collect(p, ctx, &layer, None, &mut chars);
    let figures = std::mem::take(&mut chars.figures);
    let (text, runs) = chars.finish();

    if text.is_empty() {
        let bordered = ppr.and_then(|x| x.child("pBdr")).is_some_and(|b| b.child("bottom").is_some_and(|e| e.attr("val") != Some("none")));
        if bordered && figures.is_empty() {
            out.push(Item::Block(Block::Rule { source: source.clone() }));
        }
    } else {
        let size = ir::dominant(&text, &runs).map_or(10.0, |f| f.size);
        let format = ctx.styles.resolve_para(&para, size);
        let tb = TextBlock { text, runs, style: style.clone(), format, angle: None, confidence: None, source: source.clone() };
        // Un `outlineLvl` en el párrafo manda sobre el del estilo.
        let role = match direct.outline {
            Some(l) if l < 9 => Some(Role::Heading(l + 1)),
            Some(_) => None,
            None => ctx.styles.role(&style),
        };
        let list = para.numbering.as_ref().and_then(|(id, lvl)| ctx.lists.level(id, *lvl).map(|level| (id.clone(), *lvl, level)));
        out.push(match (role, list) {
            (Some(Role::Heading(l)), _) => Item::Block(Block::Heading(Heading { level: l.max(1), body: tb })),
            (_, Some((num_id, ilvl, level))) => Item::Numbered { num_id, ilvl, level, text: tb },
            _ if ctx.styles.is_caption(&style) => Item::Caption(tb),
            _ => Item::Block(Block::Paragraph(tb)),
        });
    }
    for image in figures {
        out.push(Item::Block(Block::Figure(Figure { image, caption: vec![], source: source.clone() })));
    }
}

/// Junta los ítems de lista seguidos y pega cada leyenda a la tabla o la figura vecina.
fn group(items: Vec<Item>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut pending: Vec<(String, u8, Level, TextBlock)> = Vec::new();
    let mut caption: Option<TextBlock> = None;
    let flush = |pending: &mut Vec<(String, u8, Level, TextBlock)>, out: &mut Vec<Block>| {
        if !pending.is_empty() {
            out.push(Block::List(list(std::mem::take(pending))));
        }
    };
    let take_caption = |c: &mut Option<TextBlock>, b: &mut Block| -> bool {
        let slot = match b {
            Block::Table(t) if t.caption.is_empty() => &mut t.caption,
            Block::Figure(f) if f.caption.is_empty() => &mut f.caption,
            _ => return false,
        };
        match c.take() {
            Some(t) => {
                slot.push(Block::Paragraph(t));
                true
            }
            None => false,
        }
    };
    for item in items {
        match item {
            Item::Numbered { num_id, ilvl, level, text } => {
                if let Some(c) = caption.take() {
                    out.push(Block::Paragraph(c));
                }
                if pending.first().is_some_and(|p| p.0 != num_id && ilvl <= pending[0].1) {
                    flush(&mut pending, &mut out);
                }
                pending.push((num_id, ilvl, level, text));
            }
            Item::Caption(t) => {
                flush(&mut pending, &mut out);
                if let Some(c) = caption.take() {
                    out.push(Block::Paragraph(c));
                }
                // La leyenda de lo que acaba de terminar, o la de lo que viene.
                let mut c = Some(t);
                if let Some(last) = out.last_mut()
                    && take_caption(&mut c, last)
                {
                    continue;
                }
                caption = c;
            }
            Item::Block(mut b) => {
                flush(&mut pending, &mut out);
                if caption.is_some() && !take_caption(&mut caption, &mut b) {
                    out.push(Block::Paragraph(caption.take().unwrap()));
                }
                out.push(b);
            }
        }
    }
    flush(&mut pending, &mut out);
    if let Some(c) = caption {
        out.push(Block::Paragraph(c));
    }
    out
}

/// Ítems seguidos → una lista; los de un nivel más hondo van, como otra lista, dentro del
/// ítem anterior.
fn list(items: Vec<(String, u8, Level, TextBlock)>) -> List {
    let base = items[0].1;
    let level = items[0].2;
    let source = items[0].3.source.clone();
    let mut out: Vec<Vec<Block>> = Vec::new();
    let mut deeper: Vec<(String, u8, Level, TextBlock)> = Vec::new();
    for it in items {
        if it.1 > base {
            deeper.push(it);
            continue;
        }
        if !deeper.is_empty() {
            let nested = list(std::mem::take(&mut deeper));
            match out.last_mut() {
                Some(last) => last.push(Block::List(nested)),
                None => out.push(vec![Block::List(nested)]),
            }
        }
        out.push(vec![Block::Paragraph(it.3)]);
    }
    if !deeper.is_empty() {
        let nested = list(deeper);
        match out.last_mut() {
            Some(last) => last.push(Block::List(nested)),
            None => out.push(vec![Block::List(nested)]),
        }
    }
    let ordered = level.numbering != ir::Numbering::Bullet;
    List { ordered, start: if ordered { level.start } else { 1 }, numbering: level.numbering, delimiter: level.delimiter, items: out, source }
}

/// `w:tblLook`: los atributos nuevos o la máscara de bits vieja (`w:val`).
fn look(tbl: &El) -> (bool, bool, bool) {
    let Some(l) = tbl.child("tblPr").and_then(|p| p.child("tblLook")) else { return (true, false, true) };
    let bits = l.attr("val").and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(0);
    let on = |attr: &str, bit: u32| l.attr(attr).map_or(bits & bit != 0, |v| v == "1" || v == "true");
    (on("firstRow", 0x0020), on("lastRow", 0x0040), on("firstColumn", 0x0080))
}

fn table(tbl: &El, ctx: &Ctx, index: u32) -> Table {
    let source = Source::element(index);
    let grid: Vec<f32> = tbl.child("tblGrid").map_or(vec![], |g| g.els().filter(|c| c.name == "gridCol").map(|c| c.attr("w").and_then(|w| w.parse().ok()).unwrap_or(0.0)).collect());
    let (first_row, last_row, first_column) = look(tbl);
    let style = tbl.child("tblPr").and_then(|p| p.child("tblStyle")).and_then(|s| s.attr("val")).filter(|s| ctx.styles.exists(s)).map(String::from).unwrap_or_else(|| ctx.styles.paragraph_style(None));

    let mut rows: Vec<Row> = Vec::new();
    let mut header_rows = 0;
    // La celda que abrió una combinación vertical en cada columna: (fila, celda).
    let mut open: HashMap<u32, (usize, usize)> = HashMap::new();
    let mut ncols = grid.len() as u32;
    for tr in tbl.els().filter(|e| e.name == "tr") {
        let trpr = tr.child("trPr");
        let is_header = trpr.and_then(|p| p.child("tblHeader")).is_some_and(toggle);
        let mut col: u32 = trpr.and_then(|p| p.child("gridBefore")?.attr("val")?.parse().ok()).unwrap_or(0);
        let mut cells: Vec<Cell> = Vec::new();
        let r = rows.len();
        let mut tcs = Vec::new();
        for c in tr.els() {
            match c.name.as_str() {
                "tc" => tcs.push(c),
                // Una celda dentro de un control de contenido.
                "sdt" | "customXml" => {
                    let mut inner = Vec::new();
                    c.find_all("tc", &mut inner);
                    tcs.extend(inner);
                }
                _ => {}
            }
        }
        for tc in tcs {
            let pr = tc.child("tcPr");
            let span: u32 = pr.and_then(|p| p.child("gridSpan")?.attr("val")?.parse().ok()).unwrap_or(1).max(1);
            let vmerge = pr.and_then(|p| p.child("vMerge"));
            if let Some(v) = vmerge
                && v.attr("val") != Some("restart")
            {
                // La continuación de una celda de arriba: la agranda.
                if let Some(&(or, oc)) = open.get(&col) {
                    rows[or].cells[oc].row_span += 1;
                }
                col += span;
                continue;
            }
            let blocks = blocks(tc, ctx, &mut || index);
            let align = blocks.first().and_then(Block::text_block).map_or(Align::Left, |t| t.format.align);
            let valign = match pr.and_then(|p| p.child("vAlign")).and_then(|v| v.attr("val")) {
                Some("center") => VAlign::Center,
                Some("bottom") => VAlign::Bottom,
                _ => VAlign::Top,
            };
            let fill = pr.and_then(|p| p.child("shd")).and_then(|s| s.attr("fill")).filter(|f| f.len() == 6 && f.chars().all(|c| c.is_ascii_hexdigit())).map(|f| format!("#{}", f.to_ascii_uppercase()));
            let cell = Cell { col_span: span, valign, fill, ..Cell::new(col, align, blocks) };
            if vmerge.is_some() {
                open.insert(col, (r, cells.len()));
            } else {
                open.remove(&col);
            }
            cells.push(cell);
            col += span;
        }
        ncols = ncols.max(col);
        let label = cells.first().filter(|c| c.col == 0);
        let bold = label.is_some_and(|c| !c.text.is_empty() && c.blocks.iter().filter_map(Block::text_block).all(|t| t.runs.iter().all(|r| r.format.bold)));
        if is_header && rows.len() == header_rows {
            header_rows += 1;
        }
        rows.push(Row { format: RowFormat { bold, ..Default::default() }, cells });
    }
    // Sin filas marcadas como cabecera, `firstRow` del estilo marca la primera.
    if header_rows == 0 && first_row && rows.len() > 1 {
        header_rows = 1;
    }
    let mut body: Vec<Row> = rows.split_off(header_rows);
    let head = rows;
    let foot = if last_row && body.len() > 1 { vec![body.pop().unwrap()] } else { vec![] };
    let total: f32 = grid.iter().sum();
    let columns: Vec<Column> = (0..ncols as usize)
        .map(|c| {
            let width = if total > 0.0 && c < grid.len() { ((grid[c] / total) * 1000.0).round() / 1000.0 } else { 1.0 / ncols.max(1) as f32 };
            // La alineación más común de las celdas de esa columna.
            let aligns: Vec<Align> = body.iter().flat_map(|r| r.cells.iter()).filter(|x| x.col as usize == c && x.col_span == 1).map(|x| x.align).collect();
            let count = |a: &Align| aligns.iter().filter(|x| *x == a).count();
            let align = [Align::Left, Align::Center, Align::Right, Align::Justify].into_iter().max_by(|a, b| count(a).cmp(&count(b)).then(std::cmp::Ordering::Greater)).unwrap_or_default();
            Column { align, width }
        })
        .collect();
    Table { style, columns, label_columns: first_column as u32, head, rows: body, foot, caption: vec![], rules_below: 0, source }
}

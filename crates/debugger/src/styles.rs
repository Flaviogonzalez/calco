//! La sonda `styles`: cuánta evidencia hay de cada propiedad del catálogo de estilos (el de
//! GPUI, que nombra sus métodos como Tailwind) en la geometría de las hojas y en el documento
//! leído. Sirve para relevar qué estilos usa un corpus antes de decidir qué entra al contrato.
//!
//! Una entrada por documento (tipo `styles`) con, para cada propiedad, cuántas veces aparece,
//! sus valores más comunes y las primeras páginas donde se ve, para mirarlas con `--visual`.

use crate::{Finding, Level, Probe, Subject};
use ir::{Block, Caps, Glyph, RenderMode, Rgba, Script, Table, TextBlock};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Cuántas páginas de ejemplo se guardan por propiedad.
const EXAMPLES: usize = 3;
/// Un trazo más corto que esto (pt) cuenta como tramo de una raya punteada si tiene vecinos
/// alineados.
const DASH: f32 = 4.0;
/// Cuántos tramos cortos alineados hacen una raya punteada.
const DASH_RUN: usize = 4;

pub struct Styles;

/// Una propiedad: cuántas veces, con qué valores y dónde.
#[derive(Default)]
struct Tally {
    count: u64,
    values: BTreeMap<String, u64>,
    pages: Vec<u32>,
}

impl Tally {
    fn add(&mut self, page: u32, value: impl Into<String>, n: u64) {
        self.count += n;
        *self.values.entry(value.into()).or_default() += n;
        if !self.pages.contains(&page) && self.pages.len() < EXAMPLES {
            self.pages.push(page);
        }
    }

    fn json(&self) -> Value {
        let mut top: Vec<(&String, &u64)> = self.values.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let top: BTreeMap<&String, &u64> = top.into_iter().take(8).collect();
        json!({ "count": self.count, "values": top, "pages": self.pages })
    }
}

#[derive(Default)]
struct Survey(BTreeMap<&'static str, Tally>);

impl Survey {
    fn add(&mut self, property: &'static str, page: u32, value: impl Into<String>, n: u64) {
        self.0.entry(property).or_default().add(page, value, n);
    }
}

fn hex(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn is_black(c: Option<Rgba>) -> bool {
    c.is_none_or(|c| c[0] < 40 && c[1] < 40 && c[2] < 40)
}

/// La familia sin el prefijo de subconjunto (`ABCDEF+Arial-Bold` → `Arial-Bold`).
fn family(font: &str) -> &str {
    match font.split_once('+') {
        Some((prefix, rest)) if prefix.len() == 6 => rest,
        _ => font,
    }
}

impl Probe for Styles {
    fn name(&self) -> &'static str {
        "styles"
    }

    fn about(&self) -> &'static str {
        "cuánto aparece cada propiedad del catálogo de estilos (texto, bordes, fondos, espaciado)"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        let mut v = Survey::default();
        for page in s.pages() {
            if let Some(g) = s.geometry(page) {
                geometry(&mut v, page, &g.glyphs, &g.strokes, &g.fills, g.images.len());
            }
        }
        let mut doc = s.document.clone();
        let pages = s.pages();
        let on = |src: &ir::Source| src.first_surface().map(|i| i + 1).filter(|p| pages.contains(p));
        doc.each_text_mut(&mut |t: &mut TextBlock| {
            if let Some(page) = on(&t.source) {
                text(&mut v, page, t);
            }
        });
        tables(&mut v, &doc.blocks, &on);
        if v.0.is_empty() {
            return;
        }
        let data: BTreeMap<&str, Value> = v.0.iter().map(|(k, t)| (*k, t.json())).collect();
        let seen: Vec<&str> = v.0.keys().copied().collect();
        out.push(s.finding(self.name(), Level::Info, None, "styles", format!("{} propiedades con evidencia: {}", seen.len(), seen.join(", ")), json!(data)));
    }
}

/// Lo que dibuja la hoja: el formato de cada glifo, los trazos y los rellenos.
fn geometry(v: &mut Survey, page: u32, glyphs: &[Glyph], strokes: &[ir::Stroke], fills: &[ir::Fill], images: usize) {
    for gl in glyphs.iter().filter(|g| !g.text.trim().is_empty()) {
        v.add("text.font_family", page, family(&gl.font), 1);
        v.add("text.font_size", page, format!("{:.1}", gl.size), 1);
        // El peso junto a la familia: el que declara el PDF no siempre coincide con el nombre.
        if let Some(w) = gl.weight.filter(|w| *w != 400) {
            v.add("text.font_weight", page, format!("{w} {}", family(&gl.font)), 1);
        }
        if gl.italic {
            v.add("text.font_style", page, "italic", 1);
        }
        if !is_black(gl.color) {
            v.add("text.color", page, hex(gl.color.unwrap_or_default()), 1);
        }
        if gl.render_mode != RenderMode::Fill {
            v.add("text.render_mode", page, format!("{:?}", gl.render_mode), 1);
        }
        if gl.angle != 0.0 {
            v.add("transform.rotate", page, format!("{:.0}", gl.angle), 1);
        }
    }
    for st in strokes {
        let width = if st.horizontal { st.bbox.y1 - st.bbox.y0 } else { st.bbox.x1 - st.bbox.x0 };
        v.add("border.width", page, format!("{:.1}", width), 1);
        v.add("border.side", page, if st.horizontal { "horizontal" } else { "vertical" }, 1);
        if !is_black(st.color) {
            v.add("border.color", page, hex(st.color.unwrap_or_default()), 1);
        }
    }
    let dashed = dashed_runs(strokes);
    if dashed > 0 {
        v.add("border.style", page, "dashed (tramos alineados)", dashed);
    }
    for f in fills {
        v.add("background", page, f.color.map_or("sin color".into(), hex), 1);
    }
    if images > 0 {
        v.add("image", page, "imagen", images as u64);
    }
}

/// Rayas hechas de tramos cortos alineados: cuántas hay en la hoja.
fn dashed_runs(strokes: &[ir::Stroke]) -> u64 {
    let mut short: Vec<(i32, f32, f32)> = strokes
        .iter()
        .filter(|s| s.horizontal && s.bbox.x1 - s.bbox.x0 < DASH)
        .map(|s| ((s.bbox.y0 * 2.0).round() as i32, s.bbox.x0, s.bbox.x1))
        .collect();
    short.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut runs = 0;
    let mut k = 0;
    while k < short.len() {
        let mut n = 1;
        while k + n < short.len() && short[k + n].0 == short[k].0 && short[k + n].1 - short[k + n - 1].2 < DASH {
            n += 1;
        }
        if n >= DASH_RUN {
            runs += 1;
        }
        k += n;
    }
    runs
}

/// El formato que Layout leyó en cada texto: tramos y párrafo.
fn text(v: &mut Survey, page: u32, t: &TextBlock) {
    for r in &t.runs {
        let n = r.len as u64;
        let f = &r.format;
        if f.underline {
            v.add("text.underline", page, "underline", n);
        }
        if f.strike {
            v.add("text.strikethrough", page, "line-through", n);
        }
        if let Some(h) = &f.highlight {
            v.add("text.background_color", page, h.clone(), n);
        }
        match f.script {
            Script::Super => v.add("text.vertical_align", page, "super", n),
            Script::Sub => v.add("text.vertical_align", page, "sub", n),
            Script::Normal => {}
        }
        match f.caps {
            Caps::Small => v.add("text.font_variant", page, "small-caps", n),
            Caps::All => v.add("text.text_transform", page, "uppercase", n),
            Caps::Normal => {}
        }
        if r.link.is_some() {
            v.add("text.link", page, "link", n);
        }
    }
    let p = &t.format;
    v.add("text.text_align", page, format!("{:?}", p.align).to_lowercase(), 1);
    if p.indent.left != 0.0 {
        v.add("margin.left", page, format!("{:.0}", p.indent.left), 1);
    }
    if p.indent.right != 0.0 {
        v.add("margin.right", page, format!("{:.0}", p.indent.right), 1);
    }
    if p.indent.first_line != 0.0 {
        v.add("text.text_indent", page, format!("{:.0}", p.indent.first_line), 1);
    }
    if p.space_before != 0.0 {
        v.add("margin.top", page, format!("{:.0}", p.space_before), 1);
    }
    v.add("text.line_height", page, format!("{:.1}", p.line_height), 1);
}

/// Lo que Layout leyó en las tablas: fondos de celda, spans, rayas entre filas, alineación.
fn tables(v: &mut Survey, blocks: &[Block], on: &dyn Fn(&ir::Source) -> Option<u32>) {
    for b in blocks {
        match b {
            Block::Table(t) => {
                if let Some(page) = on(&t.source) {
                    table(v, page, t);
                }
                for r in t.head.iter().chain(&t.rows).chain(&t.foot) {
                    for c in &r.cells {
                        tables(v, &c.blocks, on);
                    }
                }
            }
            Block::List(l) => l.items.iter().for_each(|i| tables(v, i, on)),
            Block::Rule { source } => {
                if let Some(page) = on(source) {
                    v.add("border.rule", page, "raya suelta", 1);
                }
            }
            _ => {}
        }
    }
}

fn table(v: &mut Survey, page: u32, t: &Table) {
    v.add("grid.cols", page, t.columns.len().to_string(), 1);
    for c in &t.columns {
        v.add("grid.column_align", page, format!("{:?}", c.align).to_lowercase(), 1);
    }
    if t.rules_below > 0 {
        v.add("border.table_bottom", page, t.rules_below.to_string(), 1);
    }
    for r in t.head.iter().chain(&t.rows).chain(&t.foot) {
        if r.format.rules_above > 0 {
            v.add("border.row_top", page, r.format.rules_above.to_string(), 1);
        }
        if r.format.bold {
            v.add("row.font_weight", page, "bold", 1);
        }
        if r.format.indent > 0 {
            v.add("row.padding_left", page, r.format.indent.to_string(), 1);
        }
        for c in &r.cells {
            if c.col_span > 1 {
                v.add("grid.col_span", page, c.col_span.to_string(), 1);
            }
            if c.row_span > 1 {
                v.add("grid.row_span", page, c.row_span.to_string(), 1);
            }
            if let Some(f) = &c.fill {
                v.add("cell.background", page, f.clone(), 1);
            }
            v.add("cell.vertical_align", page, format!("{:?}", c.valign).to_lowercase(), 1);
        }
    }
}

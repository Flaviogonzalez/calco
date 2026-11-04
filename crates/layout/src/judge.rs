//! El juez: elige entre las propuestas de las estrategias por su coherencia con lo que la
//! hoja dibuja, nunca por lo que dice el texto.
//!
//! Cada criterio cuenta faltas de una propuesta y se mide sobre palabras, así que compara
//! propuestas que segmentan distinto. Los criterios van en orden estricto: decide el primero
//! que distingue, y si ninguno distingue, el orden de las estrategias. No hay pesos que
//! calibrar y siempre se puede decir por qué ganó una propuesta.
//!
//! El juez no trae criterios propios: los recibe por nombre ([`Judge::new`]), en orden de
//! prioridad, y qué criterios corren y en qué orden lo decide el perfil (`profile`). Un
//! criterio nuevo implementa [`Criterion`] y se registra en [`criterion`].

use crate::strategy::{Page, Part, Proposal};
use crate::words::Word;
use ir::BBox;
use std::collections::{BTreeMap, HashMap};

/// Un hueco de más de esto (× tamaño) en un renglón separa columnas: como en `regions`.
const GUTTER_GAP: f32 = 2.5;
/// Un corte entre dos celdas de una fila con menos aire que esto (× tamaño) parte una frase:
/// es el espacio entre palabras.
const WORD_SPACE: f32 = 0.35;
/// Dos palabras a menos de esto (× tamaño) de altura están en el mismo renglón.
const SAME_ROW: f32 = 0.3;
/// Distancia mínima de un trazo a los bordes de una parte para atravesarla, en puntos.
const INSIDE: f32 = 1.5;
/// Distancia de un trazo a un borde de columna para que lo represente, y de un trazo
/// horizontal al extremo de uno vertical para tocarlo, en puntos.
const EDGE: f32 = 3.5;
/// Cuánto puede pasarse una palabra del borde de su columna, en puntos.
const OVERFLOW: f32 = 2.0;
/// Una fila de borde más lejos que esto × el paso típico entre filas está despegada.
const DETACHED: f32 = 3.0;
/// Dos filas más pegadas que esto × el paso típico (o que se superponen) pueden ser una.
const SPLIT_TIGHT: f32 = 0.8;
/// Una fila de una sola celda más ancha que esto × su tabla es un renglón de texto corrido.
const PROSE_WIDTH: f32 = 0.75;
/// Un bloque de texto a menos de esto × el paso entre filas de una tabla está pegado a ella.
const ORPHAN: f32 = 3.0;
/// Un renglón de tabla tiene pocas palabras además de sus cantidades.
const ORPHAN_WORDS: usize = 8;

pub(crate) trait Criterion: Send + Sync {
    fn name(&self) -> &'static str;
    /// Cuántas faltas tiene la propuesta: menos es mejor.
    fn faults(&self, page: &Page, proposal: &Proposal) -> u32 {
        self.explain(page, proposal).len() as u32
    }
    /// Cada falta, en palabras: el texto de la parte y qué le pasa.
    fn explain(&self, page: &Page, proposal: &Proposal) -> Vec<String>;
}

fn text(p: &Part) -> String {
    rows(p).iter().map(|r| r.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" / ")
}

/// Qué decidió el juez en una hoja.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Verdict {
    /// Todas las estrategias proponen la misma lectura: no hay nada que decidir.
    Unanimous,
    /// Una lectura tiene menos faltas que las demás (o las que empatan proponen lo mismo).
    Decided,
    /// Las de menos faltas leen lo mismo (mismos bloques, texto y celdas) y difieren solo en
    /// formato derivado (alineación, sangría): no hay ambigüedad de lectura. Va la primera.
    Equivalent { candidates: Vec<usize> },
    /// Lecturas distintas con las mismas faltas: el juez no las distingue. Es un caso que
    /// todavía no se cubre, y la hoja va a cuarentena.
    Tied { candidates: Vec<usize> },
}

/// Lo que una lectura dice, sin el formato derivado: el tipo y el texto de cada bloque y, en
/// las tablas, sus columnas, su cabecera y cada celda con su lugar.
fn signature(p: &Proposal) -> Vec<String> {
    p.placed
        .iter()
        .map(|(_, b)| match b {
            ir::Block::Table(t) => {
                let cells = t.head.iter().chain(&t.rows).map(|r| r.cells.iter().map(|c| format!("{}+{}:{}", c.col, c.col_span, c.text)).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join("/");
                format!("tabla {} {} {cells}", t.columns.len(), t.head.len())
            }
            other => format!("{:?} {}", std::mem::discriminant(other), other.text_block().map_or("", |t| t.text.as_str())),
        })
        .collect()
}

/// Los criterios, del que más pesa al que menos.
pub struct Judge(Vec<Box<dyn Criterion>>);

/// Todos los criterios que el juez sabe aplicar.
pub const CRITERIA: &[&str] = &["coverage", "phrases", "rulings", "columns", "prose", "interior", "dangling", "continuity", "headed", "orphans", "packed", "gutters", "fit", "astride", "stacked", "split", "spacing", "simplicity"];

/// El criterio llamado `name`, si existe.
fn criterion(name: &str) -> Option<Box<dyn Criterion>> {
    Some(match name {
        "coverage" => Box::new(Coverage),
        "phrases" => Box::new(Phrases),
        "rulings" => Box::new(Rulings),
        "columns" => Box::new(Columns),
        "prose" => Box::new(Prose),
        "interior" => Box::new(Interior),
        "dangling" => Box::new(Dangling),
        "continuity" => Box::new(Continuity),
        "headed" => Box::new(Headed),
        "orphans" => Box::new(Orphans),
        "packed" => Box::new(Packed),
        "gutters" => Box::new(Gutters),
        "fit" => Box::new(Fit),
        "astride" => Box::new(Astride),
        "stacked" => Box::new(Stacked),
        "split" => Box::new(Split),
        "spacing" => Box::new(Spacing),
        "simplicity" => Box::new(Simplicity),
        _ => return None,
    })
}

impl Judge {
    /// Un juez con los criterios `names`, del que más pesa al que menos. Un nombre que no
    /// existe o que se repite es un error.
    pub fn new<'n>(names: impl IntoIterator<Item = &'n str>) -> Result<Self, String> {
        let mut out: Vec<Box<dyn Criterion>> = Vec::new();
        for name in names {
            if out.iter().any(|c| c.name() == name) {
                return Err(format!("criterio repetido: {name}"));
            }
            out.push(criterion(name).ok_or_else(|| format!("criterio desconocido: {name} (hay {})", CRITERIA.join(", ")))?);
        }
        Ok(Judge(out))
    }

    /// Sin el criterio `name`, para medir cuánto pesa.
    pub fn without(mut self, name: &str) -> Self {
        self.0.retain(|c| c.name() != name);
        self
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|c| c.name()).collect()
    }

    /// Las faltas de cada propuesta por criterio, y qué se decide: si todas proponen lo mismo,
    /// unanimidad; si una tiene menos faltas en orden estricto que las demás, gana; si las de
    /// menos faltas leen lo mismo con otro formato, equivalencia; si leen distinto, empate. En
    /// la equivalencia y el empate, el índice que se devuelve es el de la primera de esas.
    pub(crate) fn decide(&self, page: &Page, proposals: &[Proposal]) -> (Vec<Vec<u32>>, Verdict, usize) {
        let faults: Vec<Vec<u32>> = proposals.iter().map(|p| self.0.iter().map(|c| c.faults(page, p)).collect()).collect();
        let winner = (0..faults.len()).min_by(|&a, &b| faults[a].cmp(&faults[b]).then(a.cmp(&b))).unwrap_or(0);
        let same = |a: usize, b: usize| proposals[a].placed == proposals[b].placed;
        let verdict = if (1..proposals.len()).all(|k| same(0, k)) {
            Verdict::Unanimous
        } else {
            let best: Vec<usize> = (0..faults.len()).filter(|&k| faults[k] == faults[winner]).collect();
            if best.iter().all(|&k| same(winner, k)) {
                Verdict::Decided
            } else if best.iter().all(|&k| signature(&proposals[k]) == signature(&proposals[winner])) {
                Verdict::Equivalent { candidates: best }
            } else {
                Verdict::Tied { candidates: best }
            }
        };
        (faults, verdict, winner)
    }
}

impl Judge {
    /// Las faltas de una propuesta, criterio por criterio.
    pub(crate) fn explain(&self, page: &Page, proposal: &Proposal) -> Vec<(&'static str, Vec<String>)> {
        self.0.iter().map(|c| (c.name(), c.explain(page, proposal))).collect()
    }
}

/// Las faltas que cuenta el criterio `name` dadas sus explicaciones: una por explicación,
/// salvo `simplicity`, que cuenta partes.
pub(crate) fn count(name: &str, details: &[String], proposal: &Proposal) -> u32 {
    if name == "simplicity" { proposal.parts.len() as u32 } else { details.len() as u32 }
}

/// Una palabra, por su texto y su caja: la misma en todas las propuestas.
fn key(w: &Word) -> (String, [u32; 4]) {
    (w.text.clone(), [w.bbox.x0.to_bits(), w.bbox.y0.to_bits(), w.bbox.x1.to_bits(), w.bbox.y1.to_bits()])
}

fn bbox(p: &Part) -> BBox {
    crate::words::union(p.words.iter().map(|w| w.bbox))
}

/// Las palabras de una parte por renglón, cada uno de izquierda a derecha.
fn rows(p: &Part) -> Vec<Vec<&Word>> {
    let mut ws: Vec<&Word> = p.words.iter().collect();
    ws.sort_by(|a, b| a.bbox.y1.total_cmp(&b.bbox.y1));
    let mut out: Vec<Vec<&Word>> = Vec::new();
    for w in ws {
        match out.last_mut() {
            Some(r) if (w.bbox.y1 - r[0].bbox.y1).abs() <= SAME_ROW * w.size.max(r[0].size) => r.push(w),
            _ => out.push(vec![w]),
        }
    }
    for r in &mut out {
        r.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
    }
    out
}

/// Palabras de la hoja que la propuesta pierde o repite.
pub(crate) struct Coverage;

impl Criterion for Coverage {
    fn name(&self) -> &'static str {
        "coverage"
    }

    fn explain(&self, page: &Page, proposal: &Proposal) -> Vec<String> {
        let mut count: HashMap<(String, [u32; 4]), i64> = HashMap::new();
        for w in page.lines.iter().flat_map(|l| l.words.iter()) {
            *count.entry(key(w)).or_default() += 1;
        }
        for w in proposal.parts.iter().flat_map(|p| p.words.iter()) {
            *count.entry(key(w)).or_default() -= 1;
        }
        let mut out: Vec<String> = count.iter().filter(|(_, v)| **v != 0).flat_map(|((t, _), v)| std::iter::repeat_n(format!("{t:?} {}", if *v > 0 { "perdida" } else { "repetida" }), v.unsigned_abs() as usize)).collect();
        out.sort();
        out
    }
}

/// Partes atravesadas por un borde dibujado: un trazo vertical entre sus palabras, o uno
/// horizontal entre sus renglones (que no subraya una palabra).
pub(crate) struct Rulings;

impl Criterion for Rulings {
    fn name(&self) -> &'static str {
        "rulings"
    }

    fn explain(&self, page: &Page, proposal: &Proposal) -> Vec<String> {
        let strokes = &page.g.strokes;
        let crossed = |p: &Part| {
            let b = bbox(p);
            let vertical = strokes.iter().filter(|s| !s.horizontal).any(|s| {
                let x = (s.bbox.x0 + s.bbox.x1) / 2.0;
                let overlap = s.bbox.y1.min(b.y1) - s.bbox.y0.max(b.y0);
                x > b.x0 + INSIDE && x < b.x1 - INSIDE && overlap >= 0.5 * b.height()
            });
            let horizontal = strokes.iter().filter(|s| s.horizontal).any(|s| {
                let y = (s.bbox.y0 + s.bbox.y1) / 2.0;
                let overlap = s.bbox.x1.min(b.x1) - s.bbox.x0.max(b.x0);
                let underline = p.words.iter().any(|w| (y - w.bbox.y1).abs() <= SAME_ROW * w.size && s.bbox.x0 < w.bbox.x1 && s.bbox.x1 > w.bbox.x0);
                y > b.y0 + INSIDE && y < b.y1 - INSIDE && overlap >= 0.5 * b.width() && !underline
            });
            match (vertical, horizontal) {
                (true, _) => Some("trazo vertical"),
                (_, true) => Some("trazo horizontal"),
                _ => None,
            }
        };
        proposal.parts.iter().filter_map(|p| crossed(p).map(|why| format!("{why}: {}", text(p)))).collect()
    }
}

/// Cortes entre celdas de una fila que parten una frase: la última palabra de una celda y la
/// primera de la otra, en el mismo renglón, con el aire de un espacio entre palabras y sin un
/// trazo vertical en el medio (un borde dibujado es un corte de la hoja). Dos cantidades no
/// son una frase: importes de columnas apretadas. Va antes
/// que los bordes: que un texto corrido sigue es la evidencia más directa de la hoja, y una
/// raya dentro de la caja de un párrafo puede ser de la celda vecina.
pub(crate) struct Phrases;

impl Criterion for Phrases {
    fn name(&self) -> &'static str {
        "phrases"
    }

    fn explain(&self, page: &Page, proposal: &Proposal) -> Vec<String> {
        // Un trazo vertical entre las dos palabras es un borde dibujado: ahí el corte es de la
        // hoja, aunque haya poco aire.
        let ruled = |w: &Word, v: &Word| {
            let (a, z) = if v.bbox.x0 >= w.bbox.x0 { (w.bbox.x1, v.bbox.x0) } else { (v.bbox.x1, w.bbox.x0) };
            page.g.strokes.iter().filter(|s| !s.horizontal).any(|s| {
                let x = (s.bbox.x0 + s.bbox.x1) / 2.0;
                x >= a - 1.0 && x <= z + 1.0 && s.bbox.y0 <= w.bbox.y1 && s.bbox.y1 >= w.bbox.y0
            })
        };
        let mut by_row: BTreeMap<usize, Vec<&Part>> = BTreeMap::new();
        for p in &proposal.parts {
            if let Some(r) = p.row {
                by_row.entry(r).or_default().push(p);
            }
        }
        let mut out = Vec::new();
        for cells in by_row.values() {
            for (i, a) in cells.iter().enumerate() {
                for b in &cells[i + 1..] {
                    let tight = a.words.iter().any(|w| {
                        b.words.iter().any(|v| {
                            let same = (w.bbox.y1 - v.bbox.y1).abs() <= SAME_ROW * w.size.max(v.size);
                            let gap = if v.bbox.x0 >= w.bbox.x0 { v.bbox.x0 - w.bbox.x1 } else { w.bbox.x0 - v.bbox.x1 };
                            let amounts = ir::token::is_quantity(&w.text) && ir::token::is_quantity(&v.text);
                            same && (0.0..WORD_SPACE * w.size.max(v.size)).contains(&gap) && !ruled(w, v) && !amounts
                        })
                    });
                    if tight {
                        out.push(format!("corta una frase: {} | {}", text(a), text(b)));
                    }
                }
            }
        }
        out
    }
}

/// Una fila para `Prose`: arriba, cuántas celdas, ancho y texto.
type ProseRow = (f32, usize, f32, String);

/// Párrafos dentro de tablas: dos filas seguidas o más de una sola celda que ocupa casi todo
/// el ancho de su tabla. Una tabla no tiene renglones así: son texto corrido que quedó adentro
/// (la prosa de arriba tomada como cabecera, una nota de abajo tomada como filas).
pub(crate) struct Prose;

impl Criterion for Prose {
    fn name(&self) -> &'static str {
        "prose"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        // Por tabla, cada fila: su altura, cuántas celdas tiene, su ancho y su texto.
        let mut tables: BTreeMap<usize, BTreeMap<usize, ProseRow>> = BTreeMap::new();
        for p in &proposal.parts {
            let (Some(row), Some(t)) = (p.row, p.table) else { continue };
            let b = bbox(p);
            let e = tables.entry(t).or_default().entry(row).or_insert((b.y0, 0, 0.0, String::new()));
            e.0 = e.0.min(b.y0);
            e.1 += 1;
            e.2 = b.width();
            e.3 = text(p);
        }
        let mut out = Vec::new();
        for (t, rows) in &tables {
            let width = proposal.tables[*t].bbox.width().max(1.0);
            let mut rows: Vec<&ProseRow> = rows.values().collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            let wide: Vec<bool> = rows.iter().map(|r| r.1 == 1 && r.2 > PROSE_WIDTH * width).collect();
            for (k, r) in rows.iter().enumerate() {
                if wide[k] && ((k > 0 && wide[k - 1]) || wide.get(k + 1).copied().unwrap_or(false)) {
                    out.push(format!("renglón de texto corrido en la tabla: {}", r.3));
                }
            }
        }
        out
    }
}

/// Una fila del cuerpo: arriba, si tiene etiqueta, si tiene valores y texto.
type BodyRow = (f32, bool, bool, String);

/// Las filas del cuerpo de cada tabla, de arriba hacia abajo: (arriba, si tiene etiqueta, si
/// alguna celda de valores tiene una cantidad o un relleno, texto).
fn body_rows(proposal: &Proposal) -> BTreeMap<usize, Vec<BodyRow>> {
    let mut tables: BTreeMap<usize, BTreeMap<usize, BodyRow>> = BTreeMap::new();
    for p in &proposal.parts {
        let (Some(row), Some((t, c, _))) = (p.row, p.cell) else { continue };
        let b = bbox(p);
        let e = tables.entry(t).or_default().entry(row).or_insert((b.y0, false, false, String::new()));
        e.0 = e.0.min(b.y0);
        e.1 |= c == 0;
        e.2 |= c > 0 && p.words.iter().any(|w| ir::token::is_quantity(&w.text) || crate::table::is_filler(w));
        if !e.3.is_empty() {
            e.3.push_str(" | ");
        }
        e.3.push_str(&text(p));
    }
    tables
        .into_iter()
        .map(|(t, rows)| {
            let mut rows: Vec<_> = rows.into_values().collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            (t, rows)
        })
        .collect()
}

/// Cabeceras en el medio del cuerpo: una fila sin etiqueta y sin cantidades (fechas, rótulos
/// de columna) con filas de valores abajo es la cabecera de otra tabla, que quedó pegada a la
/// de arriba.
pub(crate) struct Interior;

impl Criterion for Interior {
    fn name(&self) -> &'static str {
        "interior"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        let mut out = Vec::new();
        for rows in body_rows(proposal).values() {
            for (k, r) in rows.iter().enumerate() {
                if k > 0 && !r.1 && !r.2 && rows[k + 1..].iter().any(|x| x.2) {
                    out.push(format!("cabecera en medio de la tabla: {}", r.3));
                }
            }
        }
        out
    }
}

/// Filas colgadas: las del cuerpo que siguen a la última con cantidades. Una tabla termina en
/// su última fila de valores; lo que viene después (una nota, el título de lo que sigue) es
/// texto. La continuación de una etiqueta es parte de su fila, así que no cuenta.
pub(crate) struct Dangling;

impl Criterion for Dangling {
    fn name(&self) -> &'static str {
        "dangling"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        let mut out = Vec::new();
        for rows in body_rows(proposal).values() {
            let Some(last) = rows.iter().rposition(|r| r.2) else { continue };
            out.extend(rows[last + 1..].iter().map(|r| format!("fila después de los valores: {}", r.3)));
        }
        out
    }
}

/// Un año suelto ("2026").
fn year(w: &Word) -> bool {
    w.text.len() == 4 && w.text.chars().all(|c| c.is_ascii_digit()) && matches!(&w.text[..2], "19" | "20")
}

/// Tablas partidas: dos tablas seguidas cuyas columnas de valores terminan en los mismos
/// bordes, con nada entre ellas más que títulos o etiquetas a la izquierda de los valores (las
/// secciones de un balance), son una tabla cortada por el aire entre secciones. Si la de abajo
/// tiene cabecera propia, es otra tabla.
pub(crate) struct Continuity;

impl Criterion for Continuity {
    fn name(&self) -> &'static str {
        "continuity"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        // Por tabla: su caja y los bordes derechos de sus columnas de valores con tinta.
        let rights = |t: usize| -> Vec<(f32, f32)> { column_ink(proposal, t).into_iter().skip(1).flatten().collect() };
        let mut order: Vec<usize> = (0..proposal.tables.len()).collect();
        order.sort_by(|&a, &b| proposal.tables[a].bbox.y0.total_cmp(&proposal.tables[b].bbox.y0));
        let mut out = Vec::new();
        for w in order.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (ra, rb) = (rights(a), rights(b));
            let (ba, bb) = (proposal.tables[a].bbox, proposal.tables[b].bbox);
            // Una debajo de la otra, en el mismo ancho.
            let stacked = bb.y0 >= ba.y1 - 1.0 && bb.x0 < ba.x1 && ba.x0 < bb.x1;
            let same = !rb.is_empty() && rb.len() == ra.len() && rb.iter().all(|(_, z)| ra.iter().any(|(_, y)| (y - z).abs() <= EDGE));
            let Some(first) = ra.iter().chain(&rb).map(|c| c.0).reduce(f32::min) else { continue };
            // Lo que hay entre las dos: bloques de texto (y nada de otra tabla), todos a la
            // izquierda de los valores.
            let between: Vec<&Part> = proposal.parts.iter().filter(|p| {
                let c = bbox(p);
                c.y0 >= ba.y1 - 1.0 && c.y1 <= bb.y0 + 1.0
            }).collect();
            let labels = between.iter().all(|p| p.table.is_none() && bbox(p).x1 < first);
            // Con cabecera propia, la de abajo es otra tabla (la de la nota siguiente).
            let headed = proposal.parts.iter().any(|p| p.head.is_some_and(|(t, _, _)| t == b));
            if stacked && same && labels && !headed {
                out.push(format!("tabla partida: {} bloques entre dos tablas con las mismas columnas", between.len()));
            }
        }
        out
    }
}

/// Cabeceras con valores: una celda de cabecera con una cantidad (que no sea un año) o un
/// relleno es una fila de datos que quedó arriba.
pub(crate) struct Headed;

impl Criterion for Headed {
    fn name(&self) -> &'static str {
        "headed"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        proposal
            .parts
            .iter()
            .filter(|p| p.head.is_some_and(|(_, c, _)| c > 0) && p.words.iter().any(|w| (ir::token::is_quantity(&w.text) && !year(w)) || crate::table::is_filler(w)))
            .map(|p| format!("valor en la cabecera: {}", text(p)))
            .collect()
    }
}

/// La tinta de las celdas de datos de cada columna de una tabla (de una sola columna): (desde,
/// hasta), o nada si la columna no tiene.
fn column_ink(proposal: &Proposal, t: usize) -> Vec<Option<(f32, f32)>> {
    let n = proposal.tables[t].edges.len().saturating_sub(1);
    let mut ink: Vec<Option<(f32, f32)>> = vec![None; n];
    for p in &proposal.parts {
        if let Some((pt, c, 1)) = p.cell
            && pt == t
            && c < n
        {
            let b = bbox(p);
            ink[c] = Some(ink[c].map_or((b.x0, b.x1), |(a, z)| (a.min(b.x0), z.max(b.x1))));
        }
    }
    ink
}

/// Rótulos a caballo: una celda de cabecera cuyo centro cae en el blanco entre columnas (fuera
/// de la tinta y de los bordes de las columnas que abarca) está centrada sobre varias y tendría
/// que abarcarlas.
pub(crate) struct Astride;

impl Criterion for Astride {
    fn name(&self) -> &'static str {
        "astride"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        let inks: Vec<Vec<Option<(f32, f32)>>> = (0..proposal.tables.len()).map(|t| column_ink(proposal, t)).collect();
        proposal
            .parts
            .iter()
            .filter_map(|p| {
                let (t, c, span) = p.head?;
                let spanned: Vec<(f32, f32)> = inks[t].get(c..c + span)?.iter().flatten().copied().collect();
                let (a, z) = (spanned.iter().map(|x| x.0).reduce(f32::min)?, spanned.iter().map(|x| x.1).reduce(f32::max)?);
                let b = bbox(p);
                let centre = (b.x0 + b.x1) / 2.0;
                // Fuera de los bordes de sus columnas en la propuesta (en una grilla dibujada, los
                // trazos: un rótulo centrado en su celda no cuenta) y de su tinta.
                let edges = &proposal.tables[t].edges;
                let (left, right) = (*edges.get(c)?, *edges.get((c + span).min(edges.len() - 1))?);
                let outside = (centre < a - OVERFLOW && centre < left - OVERFLOW) || (centre > z + OVERFLOW && centre > right + OVERFLOW);
                // Que haya otra columna con tinta del lado hacia donde se va el centro.
                let beyond = if centre > z { inks[t].get(c + span..).is_some_and(|r| r.iter().any(Option::is_some)) } else { c > 0 && inks[t][..c].iter().any(Option::is_some) };
                (outside && beyond).then(|| format!("rótulo entre columnas: {}", text(p)))
            })
            .collect()
    }
}

/// Filas que quedaron afuera: un bloque de texto pegado a una tabla (a menos de `ORPHAN` veces
/// su paso entre filas) con una cantidad o un relleno alineado a la derecha de una de sus
/// columnas.
pub(crate) struct Orphans;

impl Criterion for Orphans {
    fn name(&self) -> &'static str {
        "orphans"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        let mut out = Vec::new();
        for (t, geom) in proposal.tables.iter().enumerate() {
            let ink = column_ink(proposal, t);
            // El paso típico entre filas de la tabla.
            let mut tops: Vec<f32> = proposal.parts.iter().filter(|p| p.table == Some(t)).map(|p| bbox(p).y0).collect();
            tops.sort_by(f32::total_cmp);
            tops.dedup_by(|a, b| (*a - *b).abs() < 1.0);
            let mut steps: Vec<f32> = tops.windows(2).map(|w| w[1] - w[0]).collect();
            steps.sort_by(f32::total_cmp);
            let Some(&step) = steps.get(steps.len() / 2) else { continue };
            for p in proposal.parts.iter().filter(|p| p.table.is_none()) {
                let b = bbox(p);
                let near = (b.y0 >= geom.bbox.y1 && b.y0 - geom.bbox.y1 < ORPHAN * step) || (b.y1 <= geom.bbox.y0 && geom.bbox.y0 - b.y1 < ORPHAN * step);
                // Un renglón corto con una cantidad (no un año) alineada: en la prosa, un número
                // cae alineado por casualidad.
                let lines = rows(p);
                let aligned = lines.len() <= 3
                    && lines.iter().any(|l| {
                        let words = l.iter().filter(|w| !ir::token::is_quantity(&w.text)).count();
                        words <= ORPHAN_WORDS && l.iter().any(|w| ((ir::token::is_quantity(&w.text) && !year(w)) || crate::table::is_filler(w)) && ink.iter().skip(1).flatten().any(|(_, z)| (w.bbox.x1 - z).abs() <= EDGE))
                    });
                if near && aligned {
                    out.push(format!("fila afuera de la tabla: {}", text(p)));
                }
            }
        }
        out
    }
}

/// Celdas con varios valores en un renglón: dos cantidades (que no sean años) o rellenos en
/// una misma línea de una celda de datos, sin texto, son dos celdas que quedaron juntas.
pub(crate) struct Packed;

impl Criterion for Packed {
    fn name(&self) -> &'static str {
        "packed"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        // Un renglón sin palabras (solo cantidades, rellenos y símbolos) con dos valores o más,
        // alguno una cantidad. En un texto, un número y una raya ("NOTA 19 – OTROS") no cuentan.
        let quantity = |w: &Word| ir::token::is_quantity(&w.text) && !year(w);
        let packed = |l: &Vec<&Word>| {
            let values = l.iter().filter(|w| quantity(w) || crate::table::is_filler(w)).count();
            values >= 2 && l.iter().any(|w| quantity(w)) && !l.iter().any(|w| w.text.chars().any(char::is_alphabetic))
        };
        proposal
            .parts
            .iter()
            .filter(|p| p.cell.is_some() && rows(p).iter().any(packed))
            .map(|p| format!("varios valores en una celda: {}", text(p)))
            .collect()
    }
}

/// Partes que cruzan un canal en blanco: un hueco de columna dentro de un renglón suyo.
pub(crate) struct Gutters;

impl Criterion for Gutters {
    fn name(&self) -> &'static str {
        "gutters"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        proposal
            .parts
            .iter()
            .filter(|p| rows(p).iter().any(|r| r.windows(2).any(|w| w[1].bbox.x0 - w[0].bbox.x1 > GUTTER_GAP * w[0].size.max(w[1].size))))
            .map(|p| format!("cruza un canal: {}", text(p)))
            .collect()
    }
}

/// Bordes de una grilla dibujada que separan texto y ninguna tabla representa. Un trazo
/// vertical es borde de celda si toca rayas horizontales en sus dos extremos; separa texto si
/// hay palabras a los dos lados a su altura. Una tabla lo representa si tiene un borde de
/// columna (o su propio borde) ahí. Así una grilla leída como párrafos sueltos, o con las
/// columnas corridas, tiene faltas.
pub(crate) struct Columns;

impl Criterion for Columns {
    fn name(&self) -> &'static str {
        "columns"
    }

    fn explain(&self, page: &Page, proposal: &Proposal) -> Vec<String> {
        let strokes = &page.g.strokes;
        let x_of = |b: &BBox| (b.x0 + b.x1) / 2.0;
        let touches = |x: f32, y: f32| strokes.iter().filter(|h| h.horizontal).any(|h| h.bbox.x0 - EDGE <= x && x <= h.bbox.x1 + EDGE && ((h.bbox.y0 + h.bbox.y1) / 2.0 - y).abs() <= EDGE);
        let words: Vec<&Word> = page.lines.iter().flat_map(|l| l.words.iter()).collect();
        let mut borders: Vec<(f32, f32, f32)> = Vec::new();
        for s in strokes.iter().filter(|s| !s.horizontal && s.bbox.height() >= 4.0) {
            let (x, y0, y1) = (x_of(&s.bbox), s.bbox.y0, s.bbox.y1);
            if !(touches(x, y0) && touches(x, y1)) {
                continue;
            }
            let at = |w: &&&Word| {
                let cy = (w.bbox.y0 + w.bbox.y1) / 2.0;
                cy > y0 && cy < y1
            };
            let left = words.iter().filter(at).any(|w| w.bbox.x1 <= x + 1.0);
            let right = words.iter().filter(at).any(|w| w.bbox.x0 >= x - 1.0);
            if left && right {
                // Los tramos de un mismo borde (Word lo parte por celda) cuentan una vez.
                match borders.iter_mut().find(|b| (b.0 - x).abs() <= 1.0 && y0 <= b.2 + EDGE && y1 >= b.1 - EDGE) {
                    Some(b) => {
                        b.1 = b.1.min(y0);
                        b.2 = b.2.max(y1);
                    }
                    None => borders.push((x, y0, y1)),
                }
            }
        }
        borders
            .iter()
            .filter(|(x, y0, y1)| {
                !proposal.tables.iter().any(|t| {
                    let overlap = t.bbox.y1.min(*y1) - t.bbox.y0.max(*y0);
                    let inside = *x >= t.bbox.x0 - EDGE && *x <= t.bbox.x1 + EDGE;
                    overlap > 0.0 && inside && (t.edges.iter().any(|e| (e - x).abs() <= EDGE) || (t.bbox.x0 - x).abs() <= EDGE || (t.bbox.x1 - x).abs() <= EDGE)
                })
            })
            .map(|(x, y0, y1)| format!("borde en x {x:.0} (y {y0:.0}..{y1:.0}) que ninguna columna representa"))
            .collect()
    }
}

/// Celdas cuyas palabras se salen de su columna: un título o una línea de prosa metidos en una
/// tabla, o una etiqueta que invade las columnas de valores.
pub(crate) struct Fit;

impl Criterion for Fit {
    fn name(&self) -> &'static str {
        "fit"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        proposal
            .parts
            .iter()
            .filter_map(|p| {
                let (t, c, span) = p.cell?;
                let edges = &proposal.tables.get(t)?.edges;
                let (left, right) = (*edges.get(c)?, *edges.get((c + span).min(edges.len() - 1))?);
                let out = p.words.iter().any(|w| w.bbox.x0 < left - OVERFLOW || w.bbox.x1 > right + OVERFLOW);
                out.then(|| format!("se sale de la columna {c} ({left:.0}..{right:.0}): {}", text(p)))
            })
            .collect()
    }
}

/// Filas que son varias: dos celdas o más con dos renglones o más de cantidades a la misma
/// altura. Una celda con varios valores en lista (fechas de amortización) no cuenta: hace falta
/// que los renglones se repitan en otra celda.
pub(crate) struct Stacked;

impl Criterion for Stacked {
    fn name(&self) -> &'static str {
        "stacked"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        let mut by_row: BTreeMap<usize, Vec<&Part>> = BTreeMap::new();
        for p in &proposal.parts {
            if let (Some(r), Some(_)) = (p.row, p.table) {
                by_row.entry(r).or_default().push(p);
            }
        }
        let mut out = Vec::new();
        for cells in by_row.values() {
            // Las alturas de los renglones con cantidades de cada celda.
            let lines: Vec<Vec<(f32, f32)>> = cells
                .iter()
                .map(|p| rows(p).iter().filter(|r| r.iter().any(|w| ir::token::is_quantity(&w.text))).map(|r| (r[0].bbox.y1, r[0].size)).collect())
                .collect();
            let stacked: Vec<&Vec<(f32, f32)>> = lines.iter().filter(|l| l.len() >= 2).collect();
            let shared = stacked.iter().enumerate().any(|(i, a)| {
                stacked[i + 1..].iter().any(|b| a.iter().filter(|(y, s)| b.iter().any(|(z, t)| (y - z).abs() <= SAME_ROW * s.max(*t))).count() >= 2)
            });
            if shared {
                out.push(format!("fila con varios registros: {}", cells.iter().map(|p| text(p)).collect::<Vec<_>>().join(" | ")));
            }
        }
        out
    }
}

/// Una fila de una tabla: arriba, abajo, las columnas que ocupa y su texto.
type RowSpan = (f32, f32, Vec<usize>, String);

/// Filas partidas: dos filas seguidas de una tabla, más pegadas que el paso típico, cuyas
/// celdas ocupan columnas distintas (una completa a la otra sin chocar): son una fila, por
/// ejemplo una etiqueta centrada en altura junto a celdas de dos renglones.
pub(crate) struct Split;

impl Criterion for Split {
    fn name(&self) -> &'static str {
        "split"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        // Por tabla, cada fila: su altura, sus columnas y su texto. Las columnas salen de las
        // celdas de datos; en la cabecera, de dónde caen sus palabras.
        let mut tables: BTreeMap<usize, BTreeMap<usize, RowSpan>> = BTreeMap::new();
        for p in &proposal.parts {
            let (Some(row), Some(t)) = (p.row, p.table) else { continue };
            let Some(geom) = proposal.tables.get(t) else { continue };
            let b = bbox(p);
            let centre = (b.x0 + b.x1) / 2.0;
            let col = geom.edges.windows(2).position(|e| centre >= e[0] - OVERFLOW && centre <= e[1] + OVERFLOW).unwrap_or(0);
            let e = tables.entry(t).or_default().entry(row).or_insert((b.y0, b.y1, Vec::new(), String::new()));
            e.0 = e.0.min(b.y0);
            e.1 = e.1.max(b.y1);
            e.2.push(col);
            if !e.3.is_empty() {
                e.3.push_str(" | ");
            }
            e.3.push_str(&text(p));
        }
        let mut out = Vec::new();
        for rows in tables.values() {
            let mut rows: Vec<&RowSpan> = rows.values().collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            if rows.len() < 2 {
                continue;
            }
            let mut steps: Vec<f32> = rows.windows(2).map(|w| w[1].0 - w[0].0).collect();
            steps.sort_by(f32::total_cmp);
            let typical = steps[steps.len() / 2];
            for w in rows.windows(2) {
                let tight = w[1].0 - w[0].0 < SPLIT_TIGHT * typical || w[1].0 < w[0].1;
                let disjoint = !w[0].2.iter().any(|c| w[1].2.contains(c));
                if tight && disjoint {
                    out.push(format!("fila partida: [{}] y [{}]", w[0].3, w[1].3));
                }
            }
        }
        out
    }
}

/// Filas de borde despegadas de su tabla: la primera o la última fila separadas de su vecina
/// por más de `DETACHED` veces el paso típico entre filas. Un número de página, una firma o un
/// título suelto metidos en una tabla quedan lejos de sus filas.
pub(crate) struct Spacing;

impl Criterion for Spacing {
    fn name(&self) -> &'static str {
        "spacing"
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        // Por tabla, la caja vertical de cada fila (de las partes que tienen fila).
        let mut tables: BTreeMap<usize, BTreeMap<usize, (f32, f32, String)>> = BTreeMap::new();
        for p in &proposal.parts {
            let (Some(row), Some(t)) = (p.row, p.table) else { continue };
            let b = bbox(p);
            let e = tables.entry(t).or_default().entry(row).or_insert((b.y0, b.y1, String::new()));
            e.0 = e.0.min(b.y0);
            e.1 = e.1.max(b.y1);
            if !e.2.is_empty() {
                e.2.push(' ');
            }
            e.2.push_str(&text(p));
        }
        let mut out = Vec::new();
        for rows in tables.values() {
            let mut rows: Vec<&(f32, f32, String)> = rows.values().collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            if rows.len() < 3 {
                continue;
            }
            let mut gaps: Vec<f32> = rows.windows(2).map(|w| w[1].0 - w[0].0).collect();
            gaps.sort_by(f32::total_cmp);
            let typical = gaps[gaps.len() / 2].max(1.0);
            let n = rows.len();
            if rows[1].0 - rows[0].0 > DETACHED * typical {
                out.push(format!("primera fila despegada ({:.0} contra {typical:.0} de paso): {}", rows[1].0 - rows[0].0, rows[0].2));
            }
            if rows[n - 1].0 - rows[n - 2].0 > DETACHED * typical {
                out.push(format!("última fila despegada ({:.0} contra {typical:.0} de paso): {}", rows[n - 1].0 - rows[n - 2].0, rows[n - 1].2));
            }
        }
        out
    }
}

/// Cuántas partes usa la propuesta: entre dos que respetan lo dibujado, la explicación más
/// simple (un párrafo y no una columna de renglones sueltos).
pub(crate) struct Simplicity;

impl Criterion for Simplicity {
    fn name(&self) -> &'static str {
        "simplicity"
    }

    fn faults(&self, _page: &Page, proposal: &Proposal) -> u32 {
        proposal.parts.len() as u32
    }

    fn explain(&self, _page: &Page, proposal: &Proposal) -> Vec<String> {
        vec![format!("{} partes", proposal.parts.len())]
    }
}

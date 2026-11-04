//! Etapa 4 · Layout: el reconstructor que levanta un frontend desde el backend. Un `Back`
//! entra y un `Document` sale.
//!
//! Corre en dos fases. La local ([`layout`]) agrupa los glifos de una superficie en palabras y
//! líneas, y le pide a cada estrategia (`strategy`) una lectura de la hoja: cómo la segmenta
//! (en regiones, ver `regions`, o entera) y cómo lee cada segmento (tablas por columnas de
//! números, o los marcos con bordes como grilla, ver `lattice`). El juez (`judge`) elige una
//! por su coherencia con lo que la hoja dibuja. Es una función pura que no mira las demás
//! superficies. La de documento ([`document::compose`]) las concatena, deja los huecos en su
//! lugar, saca los encabezados y pies de página y las notas al pie, le pide la jerarquía a
//! `outline`, arma las secciones e infiere la hoja de estilos. Todo por geometría: nunca
//! asigna significado ni usa el idioma.
//!
//! Resuelve los patrones que las pasadas le dejan (`Downstream("layout")`): las palabras de
//! glifos sueltos se cortan por geometría, y el texto invisible sobre una imagen (OCR previo)
//! se lee como cualquier otro.
//!
//! Límites: dentro de una región el orden es de arriba hacia abajo (dos columnas de texto con
//! los renglones a la misma altura no se separan), una tabla sin bordes se detecta por
//! columnas de números (si es solo de texto sale como párrafos) y un PDF no declara leyendas
//! ni combinaciones verticales de celdas.

mod blocks;
pub mod document;
mod format;
pub mod inspect;
mod judge;
mod lattice;
mod lists;
mod profile;
mod regions;
mod runs;
mod strategy;
mod stream;
mod table;
mod words;

use broker::{Ctx, Output, Reconstructor};
use ir::{Align, BBox, Back, Block, Cell, Column, Document, Hash, PageLayout, ParagraphFormat, Reason, Region, Row, Source, Stroke, Surface, SurfaceGeometry, Table, TextBlock, Unresolved, hex};
use runs::{Ink, styled};
use store::Store;
use table::{Grid, GridCell};
use words::{Line, Word, union};

pub use judge::{CRITERIA, Judge, Verdict};
pub use profile::Profile;
pub use strategy::Strategies;

/// Tolerancia de alineación de columnas: las cajas de OCR son más ruidosas que las del PDF.
const COLUMN_TOL: f32 = 2.0;
const COLUMN_TOL_OCR: f32 = 4.0;
/// Una raya suelta de al menos esta fracción del ancho del texto separa el texto.
const RULE_WIDTH: f32 = 0.25;

/// El layout de la superficie `surface` del documento: su índice queda en la procedencia.
/// Los encabezados salen con nivel 0 (lo decide el documento) y los bloques sin estilo (la
/// hoja de estilos es del documento). Las estrategias y el juez son los del perfil.
pub fn layout(g: &SurfaceGeometry, surface: u32, profile: &Profile) -> PageLayout {
    layout_with(g, surface, profile.strategies(), profile.judge()).0
}

/// Qué decidió el juez en una hoja: las faltas de cada estrategia por criterio y cuál ganó.
#[derive(Debug, Clone)]
pub struct Decision {
    pub strategies: Vec<&'static str>,
    pub criteria: Vec<&'static str>,
    /// Una fila por estrategia, una columna por criterio.
    pub faults: Vec<Vec<u32>>,
    pub verdict: Verdict,
    pub winner: usize,
}

/// Como [`layout`], con las estrategias y el juez dados, y la decisión.
pub fn layout_with(g: &SurfaceGeometry, surface: u32, strategies: &Strategies, judge: &Judge) -> (PageLayout, Decision) {
    let (groups, page) = page_of(g, surface);
    // Cada estrategia propone una lectura de la hoja y el juez elige una.
    let proposals: Vec<strategy::Proposal> = strategies.iter().map(|s| s.propose(&page)).collect();
    let (faults, verdict, winner) = judge.decide(&page, &proposals);
    let decision = Decision { strategies: strategies.names(), criteria: judge.names(), faults, verdict, winner };
    let placed = proposals.into_iter().nth(winner).map(|p| p.placed).unwrap_or_default();
    (finish(&page, &groups, placed), decision)
}

/// Como [`layout`], pero un empate del juez entre lecturas distintas no se resuelve por el orden
/// de las estrategias: es un caso que todavía no se cubre, y vuelve como `Err` con la razón y
/// qué empató, para la cuarentena.
pub fn layout_checked(g: &SurfaceGeometry, surface: u32, profile: &Profile) -> Result<PageLayout, (Reason, String)> {
    let (page, d) = layout_with(g, surface, profile.strategies(), profile.judge());
    match &d.verdict {
        Verdict::Tied { candidates } => {
            let who = candidates.iter().map(|&k| format!("{} {:?}", d.strategies[k], d.faults[k])).collect::<Vec<_>>().join(", ");
            Err((Reason::Other(AMBIGUOUS.into()), format!("lecturas distintas que el juez no distingue (criterios {:?}): {who}", d.criteria)))
        }
        _ => Ok(page),
    }
}

/// La razón de la cuarentena de una hoja con un empate del juez.
pub const AMBIGUOUS: &str = "ambiguous_reading";

/// Los glifos legibles por ángulo y lo que las estrategias reciben de la hoja.
fn page_of(g: &SurfaceGeometry, surface: u32) -> (Vec<(f32, Vec<ir::Glyph>)>, strategy::Page<'_>) {
    let groups = words::readable(g);
    let horizontal: Vec<Line> = groups.iter().filter(|(a, _)| *a == 0.0).flat_map(|(_, gs)| words::lines(gs)).collect();
    let all_words = || horizontal.iter().flat_map(|l| l.words.iter());
    let body = blocks::dominant_size(all_words()).unwrap_or(10.0);
    let ocr = all_words().filter(|w| w.confidence.is_some()).count() * 2 > all_words().count();
    let tol = if ocr { COLUMN_TOL_OCR } else { COLUMN_TOL };
    let ink = Ink { strokes: &g.strokes, fills: &g.fills, links: &g.links };
    let content = if horizontal.is_empty() { BBox { x0: 0.0, y0: 0.0, x1: g.width, y1: g.height } } else { union(horizontal.iter().map(Line::bbox)) };
    (groups, strategy::Page { g, surface, lines: horizontal, body, tol, content, ink })
}

/// La hoja leída: el aire entre bloques, las columnas de texto, las listas y el texto girado.
fn finish(page: &strategy::Page, groups: &[(f32, Vec<ir::Glyph>)], mut placed: Vec<(BBox, Block)>) -> PageLayout {
    let (g, surface) = (page.g, page.surface);
    // El espacio antes y después de cada bloque de texto, contra sus vecinos.
    let boxes: Vec<BBox> = placed.iter().map(|(b, _)| *b).collect();
    for (k, (b, block)) in placed.iter_mut().enumerate() {
        if let Some(t) = block.text_block_mut() {
            let half = |v: f32| (v.max(0.0) * 2.0).round() / 2.0;
            t.format.space_before = if k > 0 { half(b.y0 - boxes[k - 1].y1) } else { 0.0 };
            t.format.space_after = boxes.get(k + 1).map_or(0.0, |n| half(n.y0 - b.y1));
        }
    }
    let columns = text_columns(&placed, page.content);
    let mut out = lists::group(placed.into_iter().map(|(_, b)| b).collect());

    // Texto girado (sellos, márgenes) al final: no es parte del flujo de la hoja.
    for (angle, gs) in groups.iter().filter(|(a, _)| *a != 0.0) {
        for lines in blocks::group(&words::lines(gs)) {
            let mut tb = text_block(&lines, &Ink::default(), ParagraphFormat::default(), Some(*angle), surface);
            tb.source = Source::on(surface, rotate_back(only_bbox(&tb.source), *angle));
            out.push(Block::Paragraph(tb));
        }
    }
    PageLayout { width: g.width, height: g.height, columns, blocks: out }
}

/// Las rayas horizontales sueltas: de al menos `RULE_WIDTH` del ancho del texto, fuera de las
/// tablas, que no subrayan una palabra ni son el lado de un recuadro. Dos rayas pegadas (una
/// doble raya) son una sola.
fn rules(strokes: &[Stroke], lines: &[Line], tables: &[BBox], content: BBox) -> Vec<BBox> {
    let words: Vec<&Word> = lines.iter().flat_map(|l| l.words.iter()).collect();
    let in_table = |b: &BBox| tables.iter().any(|t| b.y0 >= t.y0 - 3.0 && b.y1 <= t.y1 + 3.0 && b.x1 > t.x0 && b.x0 < t.x1);
    let under_word = |b: &BBox| words.iter().any(|w| (b.y0 - w.bbox.y1).abs() <= 0.3 * w.size && b.x0 < w.bbox.x1 && b.x1 > w.bbox.x0);
    let through_word = |b: &BBox| words.iter().any(|w| b.y0 > w.bbox.y0 && b.y1 < w.bbox.y1 && b.x0 < w.bbox.x1 && b.x1 > w.bbox.x0);
    let side_of_box = |b: &BBox| strokes.iter().any(|v| !v.horizontal && v.bbox.height() > 3.0 && [b.x0, b.x1].iter().any(|x| (v.bbox.x0 - x).abs() < 2.0) && v.bbox.y0 <= b.y1 + 2.0 && v.bbox.y1 >= b.y0 - 2.0);
    let mut found: Vec<BBox> = strokes
        .iter()
        .filter(|s| s.horizontal && s.bbox.width() >= RULE_WIDTH * content.width())
        .map(|s| s.bbox)
        .filter(|b| !in_table(b) && !under_word(b) && !through_word(b) && !side_of_box(b))
        .collect();
    found.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut out: Vec<BBox> = Vec::new();
    for b in found {
        match out.last_mut() {
            Some(prev) if b.y0 - prev.y1 < 3.0 && b.x0 < prev.x1 && b.x1 > prev.x0 => *prev = prev.union(b),
            _ => out.push(b),
        }
    }
    out
}

/// Columnas de texto: dos si hay párrafos a cada lado del centro de la caja de texto, sin
/// cruzarlo, y entre los dos llevan la mitad del texto o más.
fn text_columns(placed: &[(BBox, Block)], content: BBox) -> u8 {
    let mid = (content.x0 + content.x1) / 2.0;
    let (mut left, mut right, mut total) = (0usize, 0usize, 0usize);
    for (b, block) in placed {
        let Block::Paragraph(t) = block else { continue };
        let n = t.text.chars().count();
        total += n;
        if b.x1 < mid - 5.0 && b.width() > 0.25 * content.width() {
            left += n;
        } else if b.x0 > mid + 5.0 && b.width() > 0.25 * content.width() {
            right += n;
        }
    }
    let both = left > 0 && right > 0 && (left.min(right) as f32) > 0.25 * (left.max(right) as f32);
    if both && (left + right) * 2 >= total && total > 0 { 2 } else { 1 }
}

fn text_block(lines: &[Line], ink: &Ink, format: ParagraphFormat, angle: Option<f32>, surface: u32) -> TextBlock {
    let s = styled(lines, ink);
    let bbox = union(lines.iter().flat_map(|l| l.words.iter()).map(|w| w.bbox));
    TextBlock { text: s.text, runs: s.runs, style: String::new(), format, angle, confidence: s.confidence, source: Source::on(surface, bbox) }
}

/// Las palabras de una celda en sus líneas: una línea nueva cuando el pie de la palabra se
/// aleja del de la anterior.
fn cell_lines(words: &[Word]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for w in words {
        match out.last_mut() {
            Some(l) if (w.bbox.y1 - l.baseline).abs() <= 0.3 * w.size => l.words.push(w.clone()),
            _ => out.push(Line { baseline: w.bbox.y1, words: vec![w.clone()] }),
        }
    }
    out
}

/// Una tabla detectada → el contrato. La columna de etiquetas va a la izquierda; las de
/// valores, a la derecha o al centro según cómo se alinean sus números, y cada ancho es la
/// fracción del ancho de la tabla hasta el borde de la columna anterior. Las celdas no
/// llevan subrayado: las rayas de una tabla ya son `rules_above`.
/// Los bordes de las columnas de una grilla, de izquierda a derecha (uno más que columnas):
/// la de etiquetas va del borde de la tabla hasta la primera de valores; cada una de valores,
/// hasta su borde derecho.
fn grid_edges(grid: &Grid) -> Vec<f32> {
    let x0 = grid.bbox.x0;
    let mut edges = vec![x0];
    edges.push(grid.columns.first().map_or(grid.bbox.x1, |c| c.left - 2.0).max(x0));
    for c in &grid.columns {
        edges.push(c.right.max(*edges.last().unwrap()));
    }
    edges
}

fn to_table(grid: Grid, ink: &Ink, surface: u32) -> Table {
    let ink = Ink { strokes: &[], ..*ink };
    let x0 = grid.bbox.x0;
    let edges = grid_edges(&grid);
    let total = (edges.last().unwrap() - x0).max(1.0);
    let mut aligns = vec![Align::Left];
    aligns.extend(grid.columns.iter().map(|c| if c.center.is_some() { Align::Center } else { Align::Right }));
    let widths: Vec<f32> = (0..grid.ncols()).map(|i| (((edges[i + 1] - edges[i]) / total) * 1000.0).round() / 1000.0).collect();
    let columns: Vec<Column> = aligns.iter().zip(&widths).map(|(&align, &width)| Column { align, width }).collect();

    let cell = |ci: usize, gc: GridCell| {
        let align = if gc.span > 1 { Align::Center } else { aligns[ci] };
        let lines = cell_lines(&gc.words);
        let bbox = union(gc.words.iter().map(|w| w.bbox));
        let tb = text_block(&lines, &ink, ParagraphFormat { align, ..ParagraphFormat::default() }, None, surface);
        let fill = ink.fills.iter().find_map(|f| {
            let [r, g, b, _] = f.color?;
            let c = ((bbox.x0 + bbox.x1) / 2.0, (bbox.y0 + bbox.y1) / 2.0);
            let white = r > 240 && g > 240 && b > 240;
            (!white && f.bbox.x0 <= c.0 && c.0 <= f.bbox.x1 && f.bbox.y0 <= c.1 && c.1 <= f.bbox.y1).then(|| hex([r, g, b]))
        });
        Cell { col_span: gc.span as u32, fill, ..Cell::new(ci as u32, align, vec![Block::Paragraph(tb)]) }
    };
    let row = |cells: Vec<Option<GridCell>>, format| Row { format, cells: cells.into_iter().enumerate().filter_map(|(ci, c)| c.map(|c| cell(ci, c))).collect() };
    Table {
        style: String::new(),
        columns,
        label_columns: 1,
        head: grid.header.into_iter().map(|h| row(h, ir::RowFormat::default())).collect(),
        rows: grid.rows.into_iter().map(|r| row(r.cells, r.format)).collect(),
        foot: vec![],
        caption: vec![],
        rules_below: grid.rules_below,
        source: Source::on(surface, grid.bbox),
    }
}

/// Las líneas horizontales tal como las arma Layout, para depurar (`show --lines`).
#[doc(hidden)]
pub fn debug_lines(g: &SurfaceGeometry) -> Vec<String> {
    let groups = words::readable(g);
    let lines: Vec<Line> = groups.iter().filter(|(a, _)| *a == 0.0).flat_map(|(_, gs)| words::lines(gs)).collect();
    lines
        .iter()
        .map(|l| {
            let ws: Vec<String> = l.words.iter().map(|w| format!("{}@{:.0}-{:.0}{}", w.text, w.bbox.x0, w.bbox.x1, if w.bold { "*" } else { "" })).collect();
            format!("{:6.1} {:4.1}  {}", l.baseline, l.size(), ws.join(" "))
        })
        .collect()
}

/// Los tramos de glifos más chicos que su línea: (palabra, tramo, tamaño del tramo, tamaño de
/// la línea, cuánto sube su pie respecto del de la línea, si va pegado a lo anterior de su
/// palabra). Para calibrar los índices (`examples/scripts.rs`).
#[doc(hidden)]
pub fn debug_small_segments(g: &SurfaceGeometry) -> Vec<(String, String, f32, f32, f32, bool)> {
    let groups = words::readable(g);
    let mut out = Vec::new();
    for line in groups.iter().filter(|(a, _)| *a == 0.0).flat_map(|(_, gs)| words::lines(gs)) {
        let size = blocks::dominant_size(line.words.iter()).unwrap_or(10.0);
        let mut feet: Vec<f32> = line.words.iter().flat_map(|w| w.segs.iter()).filter(|s| s.1 >= 0.85 * size).map(|s| s.2).collect();
        feet.sort_by(f32::total_cmp);
        let foot = feet.get(feet.len() / 2).copied().unwrap_or(line.baseline);
        for w in &line.words {
            let chars: Vec<char> = w.text.chars().collect();
            let mut at = 0;
            for (k, (n, s, f)) in w.segs.iter().enumerate() {
                let seg: String = chars[at.min(chars.len())..(at + n).min(chars.len())].iter().collect();
                at += n;
                if *s < 0.85 * size {
                    out.push((w.text.clone(), seg, *s, size, foot - f, k > 0));
                }
            }
        }
    }
    out
}

/// Una superficie dibujada de una corrida, para los ejemplos que miden sobre el store.
#[doc(hidden)]
pub struct Drawn {
    pub origin: Hash,
    pub surface: u32,
    pub geometry: Hash,
    /// Si le corrió alguna pasada (OCR).
    pub passed: bool,
}

/// Las superficies dibujadas de los documentos de un JSONL: de `document.ready` (lo que da
/// `run`) o de documentos enteros (`--format json run`).
#[doc(hidden)]
pub fn drawn_surfaces(store: &Store, documents: &std::path::Path) -> Vec<Drawn> {
    let mut out = Vec::new();
    for line in std::fs::read_to_string(documents).unwrap().lines() {
        let doc: ir::Document = match serde_json::from_str::<ir::DocumentReady>(line) {
            Ok(d) => store.get_json(&d.document).unwrap(),
            Err(_) => serde_json::from_str(line).unwrap(),
        };
        let Some(back) = doc.back else { continue };
        let back: Back = store.get_json(&back).unwrap();
        for (i, s) in back.surfaces.into_iter().enumerate() {
            if let Surface::Drawn { geometry, passes } = s {
                out.push(Drawn { origin: doc.origin, surface: i as u32, geometry, passed: !passes.is_empty() });
            }
        }
    }
    out
}

/// Las palabras de cada línea horizontal, para medir el corte de palabras.
#[doc(hidden)]
pub fn debug_words(g: &SurfaceGeometry, spaces_only: bool) -> Vec<Vec<(String, BBox, f32)>> {
    let cut = if spaces_only { words::Cut::SpacesOnly } else { words::Cut::Geometry };
    let groups = words::readable(g);
    groups
        .iter()
        .filter(|(a, _)| *a == 0.0)
        .flat_map(|(_, gs)| words::lines_with(gs, cut))
        .map(|l| l.words.into_iter().map(|w| (w.text, w.bbox, w.size)).collect())
        .collect()
}

fn r2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// La caja de un bloque recién armado, que todavía tiene una sola región.
fn only_bbox(s: &Source) -> BBox {
    match s.regions.as_slice() {
        [Region::Surface { bbox: Some(b), .. }] => *b,
        r => unreachable!("un bloque de una sola hoja tiene una región con caja: {r:?}"),
    }
}

/// Caja del marco girado de vuelta al espacio de la página.
fn rotate_back(b: BBox, angle: f32) -> BBox {
    let (s, c) = angle.to_radians().sin_cos();
    let rot = |(x, y): (f32, f32)| (x * c - y * s, x * s + y * c);
    let pts = [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)].map(rot);
    let fold = |f: fn(f32, f32) -> f32, init: f32, pick: fn(&(f32, f32)) -> f32| r2(pts.iter().map(pick).fold(init, f));
    BBox {
        x0: fold(f32::min, f32::MAX, |p| p.0),
        y0: fold(f32::min, f32::MAX, |p| p.1),
        x1: fold(f32::max, f32::MIN, |p| p.0),
        y1: fold(f32::max, f32::MIN, |p| p.1),
    }
}

/// El reconstructor: un `Back` entra y un `Document` sale, sin jerarquía ni estilos todavía
/// (los pone el host) y sin guardar: lo guarda el host, con el linaje hasta el backend.
pub struct Reconstruct {
    name: String,
    profile: Profile,
}

impl Reconstruct {
    /// El nombre lleva el perfil (`layout@0.1.0:general`), así que queda en el linaje.
    pub fn new(profile: Profile) -> Self {
        Reconstruct { name: format!("layout@{}:{}", env!("CARGO_PKG_VERSION"), profile.name()), profile }
    }
}

impl Reconstructor for Reconstruct {
    fn name(&self) -> &str {
        &self.name
    }

    fn raise(&self, back_hash: Hash, ctx: &Ctx) -> Output<Document> {
        let store_failure = |input, e: std::io::Error| Unresolved::new("layout", input, Reason::Other("store".into()), e.to_string());
        let back: Back = match ctx.get_json(&back_hash) {
            Ok(b) => b,
            Err(e) => return vec![Err(store_failure(back_hash, e))],
        };
        let origin = back.origin;
        let info = back.info.clone();

        // Fase local: cada superficie por su lado, repartidas entre los hilos del `Ctx`.
        let surfaces: Vec<(u32, Surface)> = back.surfaces.into_iter().enumerate().map(|(i, s)| (i as u32, s)).collect();
        let locals = ctx.par_map(
            surfaces,
            || (),
            |_, (i, s)| match s {
                Surface::Drawn { geometry, .. } => match ctx.get_json::<SurfaceGeometry>(&geometry) {
                    Ok(g) => match layout_checked(&g, i, &self.profile) {
                        Ok(page) => (Ok(page), None),
                        Err((reason, detail)) => (Err(reason.clone()), Some(Unresolved::new("layout", geometry, reason, detail).on_surface(i))),
                    },
                    Err(e) => (Err(Reason::Other("store".into())), Some(store_failure(geometry, e).on_surface(i))),
                },
                Surface::Missing { reason } => (Err(reason), None),
            },
        );
        let mut out: Output<Document> = Vec::new();
        let locals = locals
            .into_iter()
            .map(|(local, failure)| {
                out.extend(failure.map(Err));
                local
            })
            .collect();

        // Fase de documento.
        out.push(Ok(document::compose(origin, Some(back_hash), locals, &info)));
        out
    }
}

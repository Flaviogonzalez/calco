//! Todo lo que Layout decidió en una hoja y por qué, como datos: los renglones, la
//! segmentación (cada marco y cada canal, con su veredicto), la propuesta de cada estrategia
//! con sus faltas una por una, cuál ganó y la hoja leída. Se recalcula desde la geometría
//! (Layout es una función pura), así que siempre describe al código que corre.

use crate::regions;
pub use crate::regions::{FrameTrace, FrameVerdict, GutterTrace, GutterVerdict, Trace};
pub use crate::stream::Attempt;
use crate::strategy::Strategies;
use crate::words::Line;
use crate::{Judge, Profile, judge};
use ir::{BBox, PageLayout, SurfaceGeometry};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub surface: u32,
    pub width: f32,
    pub height: f32,
    /// El tamaño del cuerpo de la hoja.
    pub body: f32,
    /// La tolerancia de alineación de columnas (más grande si la hoja es de OCR).
    pub tol: f32,
    pub lines: Vec<LineInfo>,
    /// La segmentación de `regions`.
    pub segmentation: Segmentation,
    /// La de las estrategias de grilla: todos los marcos, también los resaltados y los
    /// escalonados.
    pub grid_segmentation: Segmentation,
    /// Los intentos de tabla por canales en blanco (`stream`) en las regiones y marcos de
    /// `segmentation`, en orden.
    pub stream: Vec<Attempt>,
    pub strategies: Vec<StrategyInfo>,
    /// El nombre de la estrategia que ganó.
    pub winner: String,
    /// Qué decidió el juez: unanimidad, una ganadora o un empate entre lecturas distintas.
    pub verdict: crate::Verdict,
    /// La hoja leída con la estrategia que ganó.
    pub layout: PageLayout,
}

#[derive(Debug, Clone, Serialize)]
pub struct LineInfo {
    pub baseline: f32,
    pub size: f32,
    pub words: Vec<WordInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WordInfo {
    pub text: String,
    pub bbox: BBox,
    pub size: f32,
    /// El formato que Layout le lee a la palabra: el de sus glifos más lo que la hoja dibuja
    /// alrededor (subrayado, tachado, resaltado). Sin el índice, que es de cada tramo.
    pub format: ir::CharFormat,
    /// Confianza del OCR, si la palabra salió de un modelo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Segmentation {
    pub regions: Vec<RegionInfo>,
    /// Cada marco candidato y cada canal evaluado, con su veredicto.
    pub trace: Trace,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegionInfo {
    pub cell: BBox,
    /// El texto suelto de la región, un renglón por elemento.
    pub lines: Vec<String>,
    pub frames: Vec<FrameInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FrameInfo {
    pub bbox: BBox,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StrategyInfo {
    pub name: String,
    /// Cuántas partes (celdas y bloques de texto) propone.
    pub parts: usize,
    /// Las faltas por criterio, en el orden del juez.
    pub criteria: Vec<CriterionInfo>,
    /// La primera estrategia anterior que propone exactamente la misma lectura, si hay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub same_as: Option<String>,
    /// Los bloques que propone, en orden (antes del aire entre bloques y las listas).
    #[serde(skip)]
    pub blocks: Vec<ir::Block>,
    /// Dónde está cada cosa que propone: lo que mira el juez.
    #[serde(skip)]
    pub geometry: ProposalGeometry,
}

/// La geometría de una propuesta: la caja de cada bloque, los bordes de cada tabla y la caja de
/// cada parte (celda o bloque de texto).
#[derive(Debug, Clone, Default, Serialize)]
pub struct ProposalGeometry {
    /// Caja, tipo (`párrafo`, `encabezado`, `tabla`, …) y texto de cada bloque, en orden.
    pub blocks: Vec<(BBox, &'static str, String)>,
    pub tables: Vec<TableInfo>,
    pub parts: Vec<PartInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableInfo {
    pub bbox: BBox,
    /// Los bordes de sus columnas, de izquierda a derecha.
    pub edges: Vec<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartInfo {
    pub bbox: BBox,
    pub text: String,
    /// La tabla, si es una celda.
    pub table: Option<usize>,
    /// La fila (un número único en la propuesta), si es una celda.
    pub row: Option<usize>,
    /// La columna y cuántas abarca, si es una celda (de datos o de cabecera).
    pub col: Option<(usize, usize)>,
    pub head: bool,
}

/// El tipo de un bloque, en palabras.
pub fn kind(b: &ir::Block) -> &'static str {
    match b {
        ir::Block::Paragraph(_) => "párrafo",
        ir::Block::Heading(_) => "encabezado",
        ir::Block::List(_) => "lista",
        ir::Block::Table(_) => "tabla",
        ir::Block::Figure(_) => "figura",
        ir::Block::Rule { .. } => "raya",
        ir::Block::Gap { .. } => "hueco",
    }
}

fn geometry(p: &crate::strategy::Proposal) -> ProposalGeometry {
    let block_text = |b: &ir::Block| match b {
        ir::Block::Table(t) => t.head.iter().chain(&t.rows).flat_map(|r| r.cells.iter().map(|c| c.text.as_str())).collect::<Vec<_>>().join(" | "),
        _ => b.text_block().map(|t| t.text.clone()).unwrap_or_default(),
    };
    ProposalGeometry {
        blocks: p.placed.iter().map(|(b, block)| (*b, kind(block), block_text(block))).collect(),
        tables: p.tables.iter().map(|t| TableInfo { bbox: t.bbox, edges: t.edges.clone() }).collect(),
        parts: p
            .parts
            .iter()
            .map(|x| PartInfo {
                bbox: crate::words::union(x.words.iter().map(|w| w.bbox)),
                text: x.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "),
                table: x.table,
                row: x.row,
                col: x.cell.or(x.head).map(|(_, c, span)| (c, span)),
                head: x.head.is_some(),
            })
            .collect(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CriterionInfo {
    pub name: String,
    pub faults: u32,
    /// Cada falta, en palabras.
    pub details: Vec<String>,
}

pub(crate) fn text(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// La inspección de la superficie `surface`, con las estrategias y el juez del perfil.
pub fn inspect(g: &SurfaceGeometry, surface: u32, profile: &Profile) -> Inspection {
    inspect_with(g, surface, profile.strategies(), profile.judge())
}

pub fn inspect_with(g: &SurfaceGeometry, surface: u32, strategies: &Strategies, judge: &Judge) -> Inspection {
    let (groups, page) = crate::page_of(g, surface);
    let lines = page
        .lines
        .iter()
        .map(|l| LineInfo {
            baseline: l.baseline,
            size: l.size(),
            words: l.words.iter().map(|w| WordInfo { text: w.text.clone(), bbox: w.bbox, size: w.size, format: crate::runs::word_format(w, &l.words, &page.ink), confidence: w.confidence }).collect(),
        })
        .collect();
    let segmentation = |options| {
        let (rs, trace) = regions::segment_with(&page.lines, &g.strokes, page.bbox(), options);
        let regions = rs
            .iter()
            .map(|r| RegionInfo { cell: r.cell, lines: r.lines.iter().map(text).collect(), frames: r.frames.iter().map(|f| FrameInfo { bbox: f.bbox, lines: f.lines.iter().map(text).collect() }).collect() })
            .collect();
        Segmentation { regions, trace }
    };

    let mut stream = Vec::new();
    let (rs, _) = regions::segment_with(&page.lines, &g.strokes, page.bbox(), regions::Options::default());
    let groups_of_lines = rs.iter().flat_map(|r| std::iter::once((&r.lines, false)).chain(r.frames.iter().map(|f| (&f.lines, true))));
    for (lines, framed) in groups_of_lines {
        let mut i = 0;
        while i < lines.len() {
            match crate::stream::detect_traced(&lines[i..], &g.strokes, framed, &mut stream) {
                Some((range, _)) => i += range.end,
                None => break,
            }
        }
    }

    let proposals: Vec<_> = strategies.iter().map(|s| s.propose(&page)).collect();
    let (_, verdict, winner) = judge.decide(&page, &proposals);
    let names = strategies.names();
    let infos = strategies
        .iter()
        .zip(&proposals)
        .enumerate()
        .map(|(k, (s, p))| StrategyInfo {
            name: s.name().into(),
            parts: p.parts.len(),
            criteria: judge.explain(&page, p).into_iter().map(|(name, details)| CriterionInfo { name: name.into(), faults: judge::count(name, &details, p), details }).collect(),
            same_as: (0..k).find(|&j| proposals[j].placed == p.placed).map(|j| names[j].to_string()),
            blocks: p.placed.iter().map(|(_, b)| b.clone()).collect(),
            geometry: geometry(p),
        })
        .collect();
    let placed = proposals.into_iter().nth(winner).map(|p| p.placed).unwrap_or_default();
    Inspection {
        surface,
        width: g.width,
        height: g.height,
        body: page.body,
        tol: page.tol,
        lines,
        segmentation: segmentation(regions::Options::default()),
        grid_segmentation: segmentation(crate::strategy::GRIDS),
        stream,
        strategies: infos,
        winner: names.get(winner).map_or(String::new(), |n| n.to_string()),
        verdict,
        layout: crate::finish(&page, &groups, placed),
    }
}

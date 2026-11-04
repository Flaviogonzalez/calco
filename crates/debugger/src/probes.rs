//! Las sondas. Cada una dice qué mira (`about`) y qué tipos de hallazgo produce (`kind`).

use crate::{Finding, Level, Probe, Subject};
use ir::{Block, RenderMode, Surface, Table, Value};
use layout::inspect::{FrameVerdict, GutterVerdict};
use serde_json::json;
use std::collections::BTreeMap;

/// Un importe: un número con separador de miles (o decimal) de al menos cinco caracteres.
fn amount(t: &str) -> bool {
    let core = t.trim_matches(|c| c == '(' || c == ')' || c == '-');
    core.chars().filter(char::is_ascii_digit).count() >= 4 && (core.contains('.') || core.contains(',')) && ir::token::is_quantity(t)
}

/// Prosa: texto largo con muchas palabras.
fn prose(t: &str) -> bool {
    t.chars().count() > 80 && t.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 3).count() >= 10
}

fn short(t: &str, n: usize) -> String {
    let s: String = t.chars().take(n).collect();
    if t.chars().count() > n { format!("{s}…") } else { s }
}

/// La página (desde 1) de la primera región de un bloque.
fn page_of(b: &Block) -> Option<u32> {
    b.source().regions.iter().find_map(|r| match r {
        ir::Region::Surface { surface, .. } => Some(surface + 1),
        ir::Region::Element { .. } => None,
    })
}

/// Las tablas de una lista de bloques, también dentro de listas.
fn tables(blocks: &[Block]) -> Vec<&Table> {
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Table(t) => out.push(t),
            Block::List(l) => out.extend(l.items.iter().flat_map(|i| tables(i))),
            _ => {}
        }
    }
    out
}

/// De dónde salió el documento: el original, quién armó el documento y su backend, y lo que
/// quedó en cuarentena. Tipos: `chain`, `quarantine` (warn).
pub struct Lineage;

impl Probe for Lineage {
    fn name(&self) -> &'static str {
        "lineage"
    }

    fn about(&self) -> &'static str {
        "de dónde salió el documento y qué quedó en cuarentena"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        let by = |h: &ir::Hash| s.store.lineage(h).map(|l| l.generated_by).unwrap_or_default();
        let surfaces = s.back.as_ref().map_or(0, |b| b.surfaces.len());
        let missing = s.back.as_ref().map_or(0, |b| b.surfaces.iter().filter(|x| matches!(x, Surface::Missing { .. })).count());
        out.push(s.finding(
            self.name(),
            Level::Info,
            None,
            "chain",
            format!("{} → {} ({} superficies, {} sin dibujar)", s.provenance.as_deref().unwrap_or("?"), by(&s.document_hash), surfaces, missing),
            json!({
                "provenance": s.provenance,
                "origin": s.origin,
                "back": s.document.back,
                "back_generated_by": s.document.back.as_ref().map(by),
                "document": s.document_hash,
                "document_generated_by": by(&s.document_hash),
                "surfaces": surfaces,
                "missing": missing,
            }),
        ));
        let mut inputs = vec![s.origin];
        if let Some(b) = &s.back {
            inputs.extend(b.surfaces.iter().filter_map(|x| match x {
                Surface::Drawn { geometry, .. } => Some(*geometry),
                Surface::Missing { .. } => None,
            }));
        }
        for u in inputs.iter().flat_map(|h| s.store.quarantined(h).unwrap_or_default()) {
            out.push(s.finding(self.name(), Level::Warn, u.surface.map(|x| x + 1), "quarantine", format!("{}: {}", u.stage, u.detail), serde_json::to_value(&u).unwrap_or_default()));
        }
    }
}

/// Las reglas del contrato que el esquema no expresa (`Document::check`). Tipo: `violation`
/// (error).
pub struct Contract;

impl Probe for Contract {
    fn name(&self) -> &'static str {
        "contract"
    }

    fn about(&self) -> &'static str {
        "lo que el documento no cumple del contrato"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for e in s.document.check() {
            // "blocks[12]…": la página del bloque que nombra.
            let page = e.strip_prefix("blocks[").and_then(|r| r.split(']').next()?.parse::<usize>().ok()).and_then(|i| s.document.blocks.get(i)).and_then(page_of);
            if page.is_some_and(|p| s.pages.as_ref().is_some_and(|ps| !ps.contains(&p))) {
                continue;
            }
            out.push(s.finding(self.name(), Level::Error, page, "violation", e.clone(), json!({ "rule": e })));
        }
    }
}

/// Qué dibuja cada hoja: glifos, objetos de texto, trazos, rellenos, imágenes, vínculos, las
/// pasadas que corrieron (OCR) y los glifos sin mapeo. Tipos: `summary`, `unmapped` (warn),
/// `missing` (error: la hoja no se pudo dibujar).
pub struct Geometry;

impl Probe for Geometry {
    fn name(&self) -> &'static str {
        "geometry"
    }

    fn about(&self) -> &'static str {
        "qué dibuja cada hoja y qué pasadas corrieron"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let passes: Vec<String> = match s.surface(page) {
                Some(Surface::Drawn { passes, .. }) => passes.iter().map(|p| format!("{}@{}", p.pass, p.version)).collect(),
                Some(Surface::Missing { reason }) => {
                    out.push(s.finding(self.name(), Level::Error, Some(page), "missing", format!("la hoja no se dibujó: {reason:?}"), serde_json::to_value(reason).unwrap_or_default()));
                    continue;
                }
                None => continue,
            };
            let Some(g) = s.geometry(page) else { continue };
            let h = g.strokes.iter().filter(|x| x.horizontal).count();
            let invisible = g.glyphs.iter().filter(|x| x.render_mode == RenderMode::Invisible).count();
            let ocr = g.glyphs.iter().filter(|x| x.confidence.is_some()).count();
            out.push(s.finding(
                self.name(),
                Level::Info,
                Some(page),
                "summary",
                format!("{} glifos ({} de OCR), {} trazos ({} horizontales), {} rellenos, {} imágenes{}", g.glyphs.len(), ocr, g.strokes.len(), h, g.fills.len(), g.images.len(), if passes.is_empty() { String::new() } else { format!(", pasadas {}", passes.join(" ")) }),
                json!({
                    "width": g.width, "height": g.height, "rotation": g.rotation,
                    "glyphs": g.glyphs.len(), "ocr_glyphs": ocr, "invisible_glyphs": invisible,
                    "text_objects": g.text_objects,
                    "strokes": g.strokes.len(), "strokes_horizontal": h, "strokes_vertical": g.strokes.len() - h,
                    "fills": g.fills.len(), "images": g.images.len(), "links": g.links.len(),
                    "passes": passes,
                }),
            ));
            let unmapped = g.glyphs.iter().filter(|x| x.text.chars().any(|c| c == '\u{FFFD}' || ('\u{E000}'..='\u{F8FF}').contains(&c))).count();
            if unmapped > 0 {
                out.push(s.finding(self.name(), Level::Warn, Some(page), "unmapped", format!("{unmapped} glifos sin mapeo a Unicode (U+FFFD o de uso privado)"), json!({ "glyphs": unmapped })));
            }
        }
    }
}

/// Los renglones como los arma Layout, con la caja de cada palabra. Tipo: `line`. Pesada.
pub struct Lines;

impl Probe for Lines {
    fn name(&self) -> &'static str {
        "lines"
    }

    fn about(&self) -> &'static str {
        "los renglones con la caja de cada palabra"
    }

    fn heavy(&self) -> bool {
        true
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(i) = s.inspection(page) else { continue };
            for l in &i.lines {
                let text = l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
                out.push(s.finding(self.name(), Level::Info, Some(page), "line", format!("{:6.1} {:4.1}  {}", l.baseline, l.size, text), serde_json::to_value(l).unwrap_or_default()));
            }
        }
    }
}

/// Los trazos de cada hoja, con su caja: los bordes y las rayas que ve Layout. Tipo: `stroke`.
/// Pesada.
pub struct Strokes;

impl Probe for Strokes {
    fn name(&self) -> &'static str {
        "strokes"
    }

    fn about(&self) -> &'static str {
        "cada trazo de la hoja (bordes y rayas), con su caja"
    }

    fn heavy(&self) -> bool {
        true
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(g) = s.geometry(page) else { continue };
            let mut strokes: Vec<&ir::Stroke> = g.strokes.iter().collect();
            strokes.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
            for st in strokes {
                let b = st.bbox;
                let message = if st.horizontal { format!("— y {:.1}  x {:.1}..{:.1}", (b.y0 + b.y1) / 2.0, b.x0, b.x1) } else { format!("| x {:.1}  y {:.1}..{:.1}", (b.x0 + b.x1) / 2.0, b.y0, b.y1) };
                out.push(s.finding(self.name(), Level::Info, Some(page), "stroke", message, serde_json::to_value(st).unwrap_or_default()));
            }
        }
    }
}

/// Los intentos de tabla por canales en blanco (`stream`): desde qué renglón, hasta cuál, sus
/// canales y en qué terminó. Tipo: `attempt`.
pub struct Stream;

impl Probe for Stream {
    fn name(&self) -> &'static str {
        "stream"
    }

    fn about(&self) -> &'static str {
        "cada intento de tabla por canales en blanco, con sus canales y su resultado"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(i) = s.inspection(page) else { continue };
            for a in &i.stream {
                let gutters = a.gutters.iter().map(|(x0, x1)| format!("{x0:.0}..{x1:.0}")).collect::<Vec<_>>().join(" ");
                let message = format!("{} · {} renglones de tabla hasta «{}» · canales [{gutters}] · {}", short(&a.first, 60), a.rows, short(&a.last, 40), a.outcome);
                out.push(s.finding(self.name(), Level::Info, Some(page), "attempt", message, serde_json::to_value(a).unwrap_or_default()));
            }
        }
    }
}

/// Cómo se cortó cada hoja: las regiones, cada marco candidato con su veredicto y cada canal
/// vertical evaluado con su motivo, y los marcos de la segmentación de grilla (que conserva
/// resaltados y escalonados). Tipos: `regions`, `frame`, `gutter`, `grid_frame`.
pub struct Segmentation;

impl Probe for Segmentation {
    fn name(&self) -> &'static str {
        "segmentation"
    }

    fn about(&self) -> &'static str {
        "regiones, marcos y canales de cada hoja, con el motivo de cada decisión"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(i) = s.inspection(page) else { continue };
            // Los marcos de la segmentación de grilla, en las regiones que forman.
            let grid_frames: Vec<&layout::inspect::FrameInfo> = i.grid_segmentation.regions.iter().flat_map(|r| r.frames.iter()).collect();
            for f in &grid_frames {
                let b = f.bbox;
                out.push(s.finding(self.name(), Level::Info, Some(page), "grid_frame", format!("marco de grilla x {:.0}..{:.0} y {:.0}..{:.0}: {} renglones · {}", b.x0, b.x1, b.y0, b.y1, f.lines.len(), f.lines.first().map_or("", String::as_str)), serde_json::to_value(f).unwrap_or_default()));
            }
            let seg = &i.segmentation;
            let frames: usize = seg.regions.iter().map(|r| r.frames.len()).sum();
            out.push(s.finding(self.name(), Level::Info, Some(page), "regions", format!("{} regiones, {} marcos", seg.regions.len(), frames), serde_json::to_value(&seg.regions).unwrap_or_default()));
            for f in &seg.trace.frames {
                let b = f.bbox;
                let why = match &f.verdict {
                    FrameVerdict::Region => "región".to_string(),
                    FrameVerdict::Empty => "sin texto".to_string(),
                    FrameVerdict::WholeText => "encierra todo el texto: borde de página".to_string(),
                    FrameVerdict::ContinuesColumns { edges } => format!("resaltado: sigue {edges} bordes de columna del texto de arriba o abajo"),
                    FrameVerdict::ContinuesRows { rows, of } => format!("resaltado: {rows} de sus {of} tramos siguen renglones del costado"),
                };
                out.push(s.finding(self.name(), Level::Info, Some(page), "frame", format!("marco x {:.0}..{:.0} y {:.0}..{:.0}: {why}", b.x0, b.x1, b.y0, b.y1), serde_json::to_value(f).unwrap_or_default()));
            }
            for g in &seg.trace.gutters {
                let why = match &g.verdict {
                    GutterVerdict::Cut => "corta".to_string(),
                    GutterVerdict::RuleAcross => "no corta: una raya lo cruza".to_string(),
                    GutterVerdict::NotFlow { left, right } => format!("no corta: no son flujos de texto ({left} y {right} renglones)"),
                    GutterVerdict::Aligned { aligned, of } => format!("no corta: {aligned} de {of} renglones a la misma altura"),
                };
                out.push(s.finding(self.name(), Level::Info, Some(page), "gutter", format!("canal x {:.0}..{:.0} (y {:.0}..{:.0}): {why}", g.x0, g.x1, g.y0, g.y1), serde_json::to_value(g).unwrap_or_default()));
            }
        }
    }
}

/// Qué propuso cada estrategia y qué eligió el juez: la matriz de faltas por criterio, qué
/// estrategias proponen lo mismo y cada falta de la que ganó. Tipos: `decision` (unanimidad o
/// una ganadora), `equivalent` (las de menos faltas leen lo mismo con otro formato), `tie`
/// (error: lecturas distintas que el juez no distingue; la hoja va a cuarentena), `tie_diff`
/// (qué cambia entre las que empatan), `faults` (warn: la ganadora tiene faltas de coherencia),
/// `rival_faults` (las faltas de las que leen distinto y perdieron).
pub struct Strategies;

impl Probe for Strategies {
    fn name(&self) -> &'static str {
        "strategies"
    }

    fn about(&self) -> &'static str {
        "las propuestas de cada estrategia, sus faltas y cuál ganó"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(i) = s.inspection(page) else { continue };
            let row = |st: &layout::inspect::StrategyInfo| {
                let same = st.same_as.as_ref().map_or(String::new(), |o| format!(" (= {o})"));
                format!("{}{} [{}]{same}", if st.name == i.winner { "*" } else { "" }, st.name, st.criteria.iter().map(|c| c.faults.to_string()).collect::<Vec<_>>().join(" "))
            };
            let (verdict, level, kind) = match &i.verdict {
                layout::Verdict::Unanimous => ("unanimidad".to_string(), Level::Info, "decision"),
                layout::Verdict::Decided => (format!("gana {}", i.winner), Level::Info, "decision"),
                layout::Verdict::Equivalent { candidates } => (format!("equivalentes {} (solo cambia el formato), va {}", candidates.iter().map(|&k| i.strategies[k].name.as_str()).collect::<Vec<_>>().join(", "), i.winner), Level::Info, "equivalent"),
                layout::Verdict::Tied { candidates } => (format!("empate entre {}: la hoja va a cuarentena", candidates.iter().map(|&k| i.strategies[k].name.as_str()).collect::<Vec<_>>().join(", ")), Level::Error, "tie"),
            };
            out.push(s.finding(
                self.name(),
                level,
                Some(page),
                kind,
                format!("{verdict}: {}", i.strategies.iter().map(row).collect::<Vec<_>>().join("  ")),
                json!({
                    "winner": i.winner,
                    "verdict": i.verdict,
                    "criteria": i.strategies.first().map(|st| st.criteria.iter().map(|c| c.name.clone()).collect::<Vec<_>>()),
                    "strategies": i.strategies.iter().map(|st| json!({ "name": st.name, "parts": st.parts, "same_as": st.same_as, "faults": st.criteria.iter().map(|c| c.faults).collect::<Vec<_>>() })).collect::<Vec<_>>(),
                }),
            ));
            // En un empate, qué cambia entre la primera candidata y cada una de las otras.
            if let layout::Verdict::Tied { candidates } | layout::Verdict::Equivalent { candidates } = &i.verdict {
                let first = &i.strategies[candidates[0]];
                for &k in &candidates[1..] {
                    let other = &i.strategies[k];
                    if other.same_as.is_some() && other.same_as.as_deref() == first.same_as.as_deref().or(Some(first.name.as_str())) {
                        continue;
                    }
                    let diffs = crate::diff::blocks(&first.blocks, &other.blocks);
                    out.push(s.finding(
                        self.name(),
                        Level::Info,
                        Some(page),
                        "tie_diff",
                        format!("{} vs {}: {}", first.name, other.name, diffs.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("; ")),
                        json!({ "a": first.name, "b": other.name, "diffs": diffs.iter().map(|d| json!({ "kind": d.kind, "at": d.at, "detail": d.detail })).collect::<Vec<_>>() }),
                    ));
                }
            }
            // Las faltas de las rivales que leen distinto que la ganadora: por qué perdieron.
            for st in i.strategies.iter().filter(|st| st.name != i.winner && st.same_as.is_none() || st.same_as.as_deref().is_some_and(|o| o != i.winner && st.name != i.winner)) {
                for c in st.criteria.iter().filter(|c| c.name != "simplicity" && c.faults > 0) {
                    out.push(s.finding(self.name(), Level::Info, Some(page), "rival_faults", format!("{} (perdió) con {} faltas de {}", st.name, c.faults, c.name), json!({ "strategy": st.name, "criterion": c.name, "details": c.details })));
                }
            }
            let Some(w) = i.strategies.iter().find(|st| st.name == i.winner) else { continue };
            for c in w.criteria.iter().filter(|c| c.name != "simplicity" && c.faults > 0) {
                out.push(s.finding(self.name(), Level::Warn, Some(page), "faults", format!("{} con {} faltas de {}", w.name, c.faults, c.name), json!({ "strategy": w.name, "criterion": c.name, "details": c.details })));
            }
        }
    }
}

/// Las tablas de cada hoja: su forma y lo que sugiere una columna mal resuelta. Tipos:
/// `table`, `mixed_amounts` (warn: una celda con dos importes o más), `number_as_text` (warn:
/// una celda con forma de número que no tiene valor), `prose_in_cell` (warn: prosa en una
/// fila de datos; en la cabecera, un título largo es normal).
pub struct Tables;

impl Probe for Tables {
    fn name(&self) -> &'static str {
        "tables"
    }

    fn about(&self) -> &'static str {
        "forma de cada tabla y celdas que sugieren columnas mal resueltas"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(i) = s.inspection(page) else { continue };
            for (k, t) in tables(&i.layout.blocks).into_iter().enumerate() {
                let cells: Vec<&ir::Cell> = t.head.iter().chain(&t.rows).flat_map(|r| r.cells.iter()).collect();
                let valued = cells.iter().filter(|c| c.value.is_some()).count();
                let first = t.rows.first().or(t.head.first()).map(|r| r.cells.iter().map(|c| short(&c.text, 30)).collect::<Vec<_>>().join(" | ")).unwrap_or_default();
                out.push(s.finding(
                    self.name(),
                    Level::Info,
                    Some(page),
                    "table",
                    format!("tabla {k}: {} columnas, {} filas de cabecera, {} de datos, {valued} de {} celdas con valor · {first}", t.columns.len(), t.head.len(), t.rows.len(), cells.len()),
                    json!({ "index": k, "columns": t.columns.len(), "head": t.head.len(), "rows": t.rows.len(), "cells": cells.len(), "valued": valued, "source": t.source }),
                ));
                for (ri, r) in t.head.iter().chain(&t.rows).enumerate() {
                    let body = ri >= t.head.len();
                    for c in &r.cells {
                        let amounts = c.text.split_whitespace().filter(|w| amount(w)).count();
                        let at = json!({ "table": k, "row": ri, "col": c.col, "text": c.text });
                        if amounts >= 2 {
                            out.push(s.finding(self.name(), Level::Warn, Some(page), "mixed_amounts", format!("tabla {k} fila {ri} col {}: {amounts} importes en una celda: {}", c.col, short(&c.text, 80)), at));
                        } else if c.value.is_none() && c.text.split_whitespace().count() == 1 && ir::token::number_like(&c.text) {
                            out.push(s.finding(self.name(), Level::Warn, Some(page), "number_as_text", format!("tabla {k} fila {ri} col {}: {:?} parece un número pero no tiene valor", c.col, c.text), at));
                        } else if body && prose(&c.text) {
                            out.push(s.finding(self.name(), Level::Warn, Some(page), "prose_in_cell", format!("tabla {k} fila {ri} col {}: prosa en una celda: {}", c.col, short(&c.text, 80)), at));
                        }
                    }
                }
            }
        }
    }
}

/// El texto fuera de tablas: importes sueltos, que suelen ser una tabla que no se detectó.
/// Tipo: `loose_amounts` (warn).
pub struct Text;

impl Probe for Text {
    fn name(&self) -> &'static str {
        "text"
    }

    fn about(&self) -> &'static str {
        "importes fuera de tablas (una tabla que no se detectó)"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(i) = s.inspection(page) else { continue };
            for b in &i.layout.blocks {
                let Some(t) = b.text_block() else { continue };
                let amounts: Vec<&str> = t.text.split_whitespace().filter(|w| amount(w)).collect();
                // Dos importes o más en un bloque corto: no es prosa que cita un monto.
                if amounts.len() >= 2 && t.text.split_whitespace().count() <= 4 * amounts.len() {
                    out.push(s.finding(self.name(), Level::Warn, Some(page), "loose_amounts", format!("{} importes fuera de tabla: {}", amounts.len(), short(&t.text, 100)), json!({ "text": t.text, "amounts": amounts, "source": t.source })));
                }
            }
        }
    }
}

/// La jerarquía del documento: cuántos encabezados hay por nivel y cuáles quedaron sin
/// nivel. Tipos: `outline`, `unleveled` (error: un encabezado con nivel 0).
pub struct Headings;

impl Probe for Headings {
    fn name(&self) -> &'static str {
        "headings"
    }

    fn about(&self) -> &'static str {
        "encabezados por nivel y los que quedaron sin nivel"
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        let mut levels: BTreeMap<u8, usize> = BTreeMap::new();
        for b in &s.document.blocks {
            if let Block::Heading(h) = b {
                *levels.entry(h.level).or_default() += 1;
                if h.level == 0 {
                    let page = page_of(b);
                    if s.pages.as_ref().is_none_or(|ps| page.is_some_and(|p| ps.contains(&p))) {
                        out.push(s.finding(self.name(), Level::Error, page, "unleveled", format!("encabezado sin nivel: {}", short(&h.body.text, 80)), json!({ "text": h.body.text, "source": h.body.source })));
                    }
                }
            }
        }
        let summary = levels.iter().map(|(l, n)| format!("nivel {l}: {n}")).collect::<Vec<_>>().join(", ");
        out.push(s.finding(self.name(), Level::Info, None, "outline", if summary.is_empty() { "sin encabezados".into() } else { summary }, json!({ "levels": levels, "title": s.document.meta.title })));
    }
}

/// La hoja leída, bloque por bloque, como la entrega la estrategia que ganó. Tipo: `block`.
/// Pesada.
pub struct Blocks;

impl Probe for Blocks {
    fn name(&self) -> &'static str {
        "blocks"
    }

    fn about(&self) -> &'static str {
        "cada bloque de la hoja leída (párrafos, encabezados, tablas fila por fila)"
    }

    fn heavy(&self) -> bool {
        true
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(i) = s.inspection(page) else { continue };
            for (k, b) in i.layout.blocks.iter().enumerate() {
                out.push(s.finding(self.name(), Level::Info, Some(page), "block", describe_block(b), json!({ "index": k, "block": b })));
            }
        }
    }
}

fn describe_block(b: &Block) -> String {
    match b {
        Block::Paragraph(t) => format!("¶ {}", short(&t.text, 120)),
        Block::Heading(h) => format!("# {}", short(&h.body.text, 120)),
        Block::List(l) => format!("lista de {} ítems", l.items.len()),
        Block::Table(t) => {
            let rows: Vec<String> = t.head.iter().map(|r| ("H", r)).chain(t.rows.iter().map(|r| (" ", r))).map(|(tag, r)| format!("{tag} {}", r.cells.iter().map(cell).collect::<Vec<_>>().join(" | "))).collect();
            format!("tabla {} columnas\n{}", t.columns.len(), rows.join("\n"))
        }
        Block::Figure(_) => "figura".into(),
        Block::Rule { .. } => "raya".into(),
        Block::Gap { reason, .. } => format!("hueco: {reason:?}"),
    }
}

/// Lo que propone cada estrategia que no lee igual que otra anterior, bloque por bloque: para
/// ver qué hizo la que perdió. Tipo: `proposal`. Pesada.
pub struct Proposals;

impl Probe for Proposals {
    fn name(&self) -> &'static str {
        "proposals"
    }

    fn about(&self) -> &'static str {
        "los bloques que propone cada estrategia distinta (también las que perdieron)"
    }

    fn heavy(&self) -> bool {
        true
    }

    fn run(&self, s: &Subject, out: &mut Vec<Finding>) {
        for page in s.pages() {
            let Some(i) = s.inspection(page) else { continue };
            for st in i.strategies.iter().filter(|st| st.same_as.is_none()) {
                for (k, b) in st.blocks.iter().enumerate() {
                    out.push(s.finding(self.name(), Level::Info, Some(page), "proposal", format!("{}: {}", st.name, describe_block(b)), json!({ "strategy": st.name, "index": k, "block": b })));
                }
            }
        }
    }
}

fn cell(c: &ir::Cell) -> String {
    let v = match &c.value {
        Some(Value::Num(n)) => format!("#{n}"),
        Some(Value::Date(d)) => format!("<{d}>"),
        Some(Value::Percent(p)) => format!("{p}%"),
        Some(Value::Money { num, currency }) => format!("{currency}#{num}"),
        None => format!("{:?}", short(&c.text, 40)),
    };
    let span = if c.col_span > 1 { format!("×{}", c.col_span) } else { String::new() };
    format!("{}:{v}{span}", c.col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_need_separators_and_digits() {
        assert!(amount("1.028.518.495"));
        assert!(amount("(38.357.121)"));
        assert!(!amount("2026"));
        assert!(!amount("30/06/2026"));
        assert!(!amount("17"));
    }
}

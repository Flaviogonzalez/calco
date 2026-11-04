//! Marco con bordes → grilla, por lo que dibuja la hoja y no por el contenido.
//!
//! Reglas:
//!   1. Columnas: los trazos verticales del marco, agrupados por x (una doble raya es un solo
//!      borde). Sin bordes interiores no hay grilla y el marco se lee de otra manera.
//!   2. Celdas: cada renglón se parte por los bordes que lo atraviesan a su altura; donde un
//!      borde no llega, la celda abarca varias columnas (`span`).
//!   3. Filas: franjas entre rayas que cruzan el marco entero. Una franja con un registro a
//!      lo sumo (un renglón con etiqueta en la primera columna y un valor en otra celda; una
//!      cabecera no tiene ninguno)
//!      es una sola fila, con celdas de varias líneas centradas como vengan. En una franja
//!      con varios registros, cada renglón es una fila, y un renglón se suma a la fila
//!      anterior si completa sus celdas sin pisar valores: una etiqueta partida en dos
//!      líneas, o los importes centrados entre las dos líneas de su etiqueta.
//!      Con `Rows::Lines`, toda franja con valores se lee renglón por renglón.
//!   4. Cabecera: las filas antes de la primera con cantidades.
//!   5. Cortes: donde ningún borde (tampoco los de los costados) pasa por el blanco entre dos
//!      filas, la grilla termina y empieza otra. Tablas apiladas que se unieron en un marco por compartir bordes
//!      salen separadas; una cabecera pegada a su cuerpo, cuyos bordes siguen, no.
//!   6. Las columnas que quedaron sin ninguna celda (espaciadoras) se descartan.

use crate::table::{Column, Grid, GridCell, GridRow, prune_empty_columns};
use crate::words::{Line, Word};
use ir::{BBox, RowFormat, Stroke};

/// Trazos verticales a menos de esto (en x) son el mismo borde: una doble raya.
const SAME_EDGE: f32 = 3.0;
/// Margen para que un trazo cuente como del marco, o un borde llegue a un renglón.
const SLACK: f32 = 2.0;
/// Un borde que se interrumpe menos que esto sigue: entre las dos líneas de una doble raya
/// los bordes verticales suelen cortarse un par de puntos.
const HOLE: f32 = 5.0;
/// Una raya cruza el marco si cubre esta fracción de su ancho.
const FULL: f32 = 0.9;
/// Dos renglones seguidos pueden ser la misma fila si sus pies están a menos de esto × el paso
/// típico entre renglones de la franja.
const TIGHT: f32 = 0.8;

/// Las celdas de un renglón o de una fila: (columna de inicio, cuántas abarca, palabras).
type Cells = Vec<(usize, usize, Vec<Word>)>;

fn is_value(w: &Word) -> bool {
    ir::token::is_quantity(&w.text)
}

/// Cómo se arman las filas de una franja con valores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rows {
    /// Una franja con un registro a lo sumo es una fila (regla 3).
    Bands,
    /// Cada renglón con valores es una fila, aunque la franja tenga un solo registro: para las
    /// tablas sin rayas entre filas cuyas filas de valores no llevan etiqueta.
    Lines,
}

/// Las grillas del marco `bbox` con sus renglones (una, o varias si los bordes se cortan entre
/// filas), o nada si el marco no tiene bordes interiores.
pub(crate) fn read(bbox: BBox, lines: &[Line], strokes: &[Stroke], mode: Rows) -> Option<Vec<Grid>> {
    let inside = |b: &BBox| b.x0 >= bbox.x0 - SLACK && b.x1 <= bbox.x1 + SLACK && b.y0 >= bbox.y0 - SLACK && b.y1 <= bbox.y1 + SLACK;
    let verticals: Vec<&Stroke> = strokes.iter().filter(|s| !s.horizontal && inside(&s.bbox)).collect();
    let horizontals: Vec<BBox> = strokes.iter().filter(|s| s.horizontal && inside(&s.bbox)).map(|s| s.bbox).collect();

    // 1. Bordes: x agrupadas, cada uno con los tramos de altura que cubre.
    let mut xs: Vec<f32> = verticals.iter().map(|s| (s.bbox.x0 + s.bbox.x1) / 2.0).collect();
    xs.sort_by(f32::total_cmp);
    let mut edges: Vec<(f32, Vec<(f32, f32)>)> = Vec::new();
    for x in xs {
        match edges.last_mut() {
            Some((e, _)) if x - *e <= SAME_EDGE => {}
            _ => edges.push((x, Vec::new())),
        }
    }
    for s in &verticals {
        let x = (s.bbox.x0 + s.bbox.x1) / 2.0;
        if let Some(e) = edges.iter_mut().find(|(e, _)| (x - *e).abs() <= SAME_EDGE) {
            e.1.push((s.bbox.y0, s.bbox.y1));
        }
    }
    // El marco siempre cierra a los costados, aunque su borde sea de otra figura.
    if edges.first().is_none_or(|e| e.0 > bbox.x0 + SAME_EDGE) {
        edges.insert(0, (bbox.x0, vec![(bbox.y0, bbox.y1)]));
    }
    if edges.last().is_none_or(|e| e.0 < bbox.x1 - SAME_EDGE) {
        edges.push((bbox.x1, vec![(bbox.y0, bbox.y1)]));
    }
    let n = edges.len();
    if n < 3 {
        return None;
    }
    let ncols = n - 1;
    let crosses = |k: usize, y: f32| k == 0 || k == n - 1 || edges[k].1.iter().any(|(a, b)| y >= a - SLACK && y <= b + SLACK);
    let col_of = |x: f32| (0..ncols).find(|&c| x < edges[c + 1].0).unwrap_or(ncols - 1);

    // 2. Cada renglón en sus celdas: (columna de inicio, abarca, palabras).
    struct Text {
        cells: Cells,
        /// Los bordes que atraviesan el renglón.
        open: Vec<usize>,
        top: f32,
        bottom: f32,
    }
    let split = |ws: &[&Word], y: f32| -> Cells {
        let open: Vec<usize> = (0..n).filter(|&k| crosses(k, y)).collect();
        let mut cells: Cells = open.windows(2).map(|w| (w[0], w[1] - w[0], Vec::new())).collect();
        for w in ws {
            let c = col_of((w.bbox.x0 + w.bbox.x1) / 2.0);
            if let Some(cell) = cells.iter_mut().find(|(s, span, _)| c >= *s && c < s + span) {
                cell.2.push((*w).clone());
            }
        }
        cells.retain(|c| !c.2.is_empty());
        cells
    };
    let texts: Vec<Text> = lines
        .iter()
        .filter(|l| !l.words.is_empty())
        .map(|l| {
            let b = l.bbox();
            let ws: Vec<&Word> = l.words.iter().collect();
            let y = (b.y0 + b.y1) / 2.0;
            Text { cells: split(&ws, y), open: (0..n).filter(|&k| crosses(k, y)).collect(), top: b.y0, bottom: b.y1 }
        })
        .collect();
    if texts.is_empty() {
        return None;
    }

    // 3. Franjas entre rayas que cruzan el marco entero.
    // Word parte cada raya por celda: los tramos a la misma altura cuentan juntos.
    let mut by_y: Vec<(f32, Vec<(f32, f32)>)> = Vec::new();
    let mut hs: Vec<&BBox> = horizontals.iter().collect();
    hs.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    for h in hs {
        let y = (h.y0 + h.y1) / 2.0;
        match by_y.last_mut() {
            Some((at, iv)) if (y - *at).abs() <= 1.0 => iv.push((h.x0, h.x1)),
            _ => by_y.push((y, vec![(h.x0, h.x1)])),
        }
    }
    let covered = |mut iv: Vec<(f32, f32)>| {
        iv.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut total, mut at) = (0.0, bbox.x0);
        for (a, z) in iv {
            let (a, z) = (a.max(at), z.min(bbox.x1));
            if z > a {
                total += z - a;
                at = z;
            }
        }
        total
    };
    let full: Vec<f32> = by_y.into_iter().filter(|(_, iv)| covered(iv.clone()) >= FULL * bbox.width()).map(|(y, _)| y).collect();
    let band_of = |t: &Text| full.iter().filter(|&&y| y < (t.top + t.bottom) / 2.0).count();
    let mut rows: Vec<(Cells, f32, f32)> = Vec::new();
    let mut k = 0;
    while k < texts.len() {
        let band = band_of(&texts[k]);
        let mut j = k;
        while j + 1 < texts.len() && band_of(&texts[j + 1]) == band {
            j += 1;
        }
        let group = &texts[k..=j];
        // Registros de la franja: renglones con su etiqueta (en la primera columna con texto)
        // y un valor en otra celda.
        let first = group.iter().flat_map(|t| t.cells.iter().map(|c| c.0)).min().unwrap_or(0);
        let records = group.iter().filter(|t| t.cells.iter().any(|c| c.0 == first) && t.cells.iter().any(|c| c.0 != first && c.2.iter().any(is_value))).count();
        let valued = group.iter().any(|t| t.cells.iter().any(|c| c.2.iter().any(is_value)));
        if records <= 1 && (mode == Rows::Bands || !valued) {
            // Una fila por tramo de renglones con los mismos bordes: las celdas de varias líneas
            // van juntas, y un rótulo que abarca columnas (un borde que no lo atraviesa) es otra
            // fila.
            let mut start = 0;
            while start < group.len() {
                let mut end = start + 1;
                while end < group.len() && group[end].open == group[start].open {
                    end += 1;
                }
                let chunk = &group[start..end];
                let (top, bottom) = (chunk[0].top, chunk[chunk.len() - 1].bottom);
                let ws: Vec<&Word> = chunk.iter().flat_map(|t| t.cells.iter().flat_map(|c| c.2.iter())).collect();
                rows.push((split(&ws, (top + bottom) / 2.0), top, bottom));
                start = end;
            }
        } else {
            // El paso típico entre renglones de la franja: lo que va más pegado es la misma fila.
            let mut steps: Vec<f32> = group.windows(2).map(|w| w[1].bottom - w[0].bottom).collect();
            steps.sort_by(f32::total_cmp);
            let typical = steps.get(steps.len() / 2).copied().unwrap_or(f32::MAX);
            for (i, t) in group.iter().enumerate() {
                let joins = i > 0 && rows.last().is_some_and(|(cells, _, bottom)| {
                    let tight = t.bottom - bottom < TIGHT * typical;
                    let numbers = |cs: &[(usize, usize, Vec<Word>)], s: usize| cs.iter().filter(|c| c.0 == s).any(|c| c.2.iter().any(is_value));
                    let overlap: Vec<usize> = t.cells.iter().map(|c| c.0).filter(|s| cells.iter().any(|c| c.0 == *s)).collect();
                    let clean = overlap.iter().all(|&s| !numbers(cells, s) && !numbers(&t.cells, s));
                    let has_values = t.cells.iter().any(|c| c.2.iter().any(is_value));
                    let prev_values = cells.iter().any(|c| c.2.iter().any(is_value));
                    let bold = |cs: &[(usize, usize, Vec<Word>)]| cs.iter().flat_map(|c| c.2.iter()).all(|w| w.bold);
                    // Con valores, solo si completa la fila sin pisar nada (los importes de una
                    // etiqueta partida); sin valores, la etiqueta que sigue, del mismo peso.
                    tight && clean && if has_values { overlap.is_empty() && !prev_values } else { overlap.is_empty() || prev_values || bold(cells) == bold(&t.cells) }
                });
                if joins {
                    let (cells, _, bottom) = rows.last_mut().unwrap();
                    for c in &t.cells {
                        match cells.iter_mut().find(|x| x.0 == c.0) {
                            Some(x) => x.2.extend(c.2.iter().cloned()),
                            None => cells.push(c.clone()),
                        }
                    }
                    cells.sort_by_key(|c| c.0);
                    *bottom = t.bottom;
                } else {
                    rows.push((t.cells.clone(), t.top, t.bottom));
                }
            }
        }
        k = j + 1;
    }

    // Rayas entre una fila y la siguiente.
    let rules_between = |top: f32, bottom: f32| {
        let mut ys: Vec<f32> = horizontals.iter().map(|h| (h.y0 + h.y1) / 2.0).filter(|&y| y > top && y < bottom).collect();
        ys.sort_by(f32::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        ys.len().min(u8::MAX as usize) as u8
    };

    // 5. Cortes: entre dos filas por cuyo blanco no pasa ningún borde (ni los de los costados),
    // la grilla se termina y empieza otra (tablas apiladas que se unieron por compartir bordes).
    // Un título que abarca toda la tabla no tiene bordes interiores, pero los costados lo cruzan.
    let covers = |k: usize, from: f32, to: f32| {
        let mut iv: Vec<(f32, f32)> = edges[k].1.clone();
        iv.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut at = from;
        for (y0, y1) in iv {
            if y0 > at + HOLE {
                break;
            }
            at = at.max(y1);
        }
        at >= to - HOLE
    };
    let mut groups: Vec<std::ops::Range<usize>> = Vec::new();
    let mut start = 0;
    for k in 1..rows.len() {
        let (gap_top, gap_bottom) = (rows[k - 1].2, rows[k].1);
        let joined = gap_bottom <= gap_top || (0..n).any(|e| covers(e, gap_top, gap_bottom));
        if !joined {
            groups.push(start..k);
            start = k;
        }
    }
    groups.push(start..rows.len());

    let to_cells = |cells: &[(usize, usize, Vec<Word>)]| -> Vec<Option<GridCell>> {
        let mut out: Vec<Option<GridCell>> = vec![None; ncols];
        for (s, span, ws) in cells {
            out[*s] = Some(GridCell { words: ws.clone(), span: *span as u16 });
        }
        out
    };
    let mut grids = Vec::new();
    for g in groups {
        let rows = &rows[g];
        let top = if grids.is_empty() { bbox.y0 } else { rows[0].1 - SLACK };
        let bottom = rows[rows.len() - 1].2;
        // 4. Cabecera hasta la primera fila con cantidades.
        let first_valued = rows.iter().position(|(cells, _, _)| cells.iter().any(|c| c.0 > 0 && c.2.iter().any(is_value))).unwrap_or(0);
        let header: Vec<Vec<Option<GridCell>>> = rows[..first_valued].iter().map(|(c, _, _)| to_cells(c)).collect();
        let mut body: Vec<GridRow> = Vec::new();
        let mut prev_bottom = rows.get(first_valued.wrapping_sub(1)).map_or(top, |r| r.2);
        for (cells, top, bottom) in &rows[first_valued..] {
            let label: Vec<&Word> = cells.iter().filter(|c| c.0 == 0).flat_map(|c| c.2.iter()).collect();
            body.push(GridRow { cells: to_cells(cells), format: RowFormat { bold: !label.is_empty() && label.iter().all(|w| w.bold), indent: 0, rules_above: rules_between(prev_bottom, *top) } });
            prev_bottom = *bottom;
        }
        let columns: Vec<Column> = (1..ncols).map(|c| Column { left: edges[c].0, right: edges[c + 1].0, center: None }).collect();
        let below = rules_between(prev_bottom, bottom + 2.0 * SLACK);
        let mut grid = Grid { columns, header, rows: body, rules_below: below, bbox: BBox { y0: top, y1: bottom + SLACK, ..bbox } };
        prune_empty_columns(&mut grid);
        grids.push(grid);
    }
    Some(grids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x0: f32, baseline: f32, bold: bool) -> Word {
        let w = 5.0 * text.chars().count() as f32;
        Word { text: text.into(), bbox: BBox { x0, y0: baseline - 8.0, x1: x0 + w, y1: baseline }, size: 8.0, bold, italic: false, confidence: None, font: "Arial".into(), color: [0, 0, 0], segs: vec![] }
    }

    fn line(words: &[(&str, f32)], baseline: f32) -> Line {
        Line { baseline, words: words.iter().map(|(t, x)| word(t, *x, baseline, false)).collect() }
    }

    fn v(x: f32, y0: f32, y1: f32) -> Stroke {
        Stroke { bbox: BBox { x0: x, y0, x1: x + 0.5, y1 }, horizontal: false, filled: true, color: None }
    }

    fn h(x0: f32, x1: f32, y: f32) -> Stroke {
        Stroke { bbox: BBox { x0, y0: y, x1, y1: y + 0.5 }, horizontal: true, filled: true, color: None }
    }

    fn texts(cells: &[Option<GridCell>]) -> Vec<String> {
        cells.iter().map(|c| c.as_ref().map_or("·".into(), |c| format!("{}{}", c.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), if c.span > 1 { format!("×{}", c.span) } else { String::new() }))).collect()
    }

    /// Cabecera de dos líneas en celdas, un título que abarca todo y una fila de datos que
    /// en el texto corrido se pegaría ("7.625 A").
    #[test]
    fn ruled_cells_split_where_the_borders_are() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 300.0, y1: 80.0 };
        let mut strokes = vec![h(0.0, 300.0, 0.0), h(0.0, 300.0, 20.0), h(0.0, 300.0, 50.0), h(0.0, 300.0, 80.0), v(0.0, 0.0, 80.0), v(300.0, 0.0, 80.0)];
        // Bordes interiores solo debajo del título.
        strokes.extend([v(100.0, 20.0, 80.0), v(200.0, 20.0, 80.0)]);
        let lines = vec![line(&[("Capital", 120.0)], 14.0), line(&[("Acciones", 10.0), ("Total", 110.0), ("Tipo", 210.0)], 32.0), line(&[("en", 10.0), ("capital", 110.0)], 42.0), line(&[("7.625", 60.0), ("A", 150.0), ("1.000", 250.0)], 70.0)];
        let g = read(bbox, &lines, &strokes, Rows::Bands).unwrap().remove(0);
        assert_eq!(g.header.len(), 2);
        assert_eq!(texts(&g.header[0]), ["Capital×3", "·", "·"]);
        assert_eq!(texts(&g.header[1]), ["Acciones en", "Total capital", "Tipo"]);
        assert_eq!(texts(&g.rows[0].cells), ["7.625", "A", "1.000"]);
    }

    /// Una etiqueta en dos líneas con los importes centrados entre las dos.
    #[test]
    fn wrapped_label_and_centered_values_are_one_row() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 300.0, y1: 70.0 };
        let strokes = vec![h(0.0, 300.0, 0.0), h(0.0, 300.0, 70.0), v(0.0, 0.0, 70.0), v(150.0, 0.0, 70.0), v(300.0, 0.0, 70.0)];
        let lines = vec![
            line(&[("Sueldos", 10.0), ("4.278", 200.0)], 12.0),
            line(&[("Cargas", 10.0), ("1.058", 200.0)], 24.0),
            line(&[("Honorarios", 10.0)], 36.0),
            line(&[("918.379", 200.0)], 42.0),
            line(&[("Fiscalizadora", 10.0)], 48.0),
            line(&[("Diversos", 10.0), ("5.619", 200.0)], 60.0),
        ];
        let g = read(bbox, &lines, &strokes, Rows::Bands).unwrap().remove(0);
        assert_eq!(g.rows.len(), 4);
        assert_eq!(texts(&g.rows[2].cells), ["Honorarios Fiscalizadora", "918.379"]);
        assert_eq!(texts(&g.rows[3].cells), ["Diversos", "5.619"]);
    }

    /// Cada fila entre rayas, con sus celdas de varias líneas centradas a distintas alturas.
    #[test]
    fn a_ruled_band_with_one_record_is_one_row() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 300.0, y1: 80.0 };
        let mut strokes = vec![h(0.0, 300.0, 0.0), h(0.0, 300.0, 40.0), h(0.0, 300.0, 80.0)];
        strokes.extend([v(0.0, 0.0, 80.0), v(100.0, 0.0, 80.0), v(200.0, 0.0, 80.0), v(300.0, 0.0, 80.0)]);
        let lines = vec![
            line(&[("Obligaciones", 10.0), ("Variable", 210.0)], 12.0),
            line(&[("33", 110.0), ("BADLAR", 210.0)], 21.0),
            line(&[("Negociables", 10.0), ("+5,99", 210.0)], 30.0),
            line(&[("Obligaciones", 10.0), ("Fija", 210.0)], 52.0),
            line(&[("34", 110.0), ("2,55", 210.0)], 61.0),
            line(&[("Negociables", 10.0)], 70.0),
        ];
        let g = read(bbox, &lines, &strokes, Rows::Bands).unwrap().remove(0);
        assert_eq!(g.rows.len(), 2);
        assert_eq!(texts(&g.rows[0].cells), ["Obligaciones Negociables", "33", "Variable BADLAR +5,99"]);
    }

    /// Un rótulo centrado que abarca dos columnas, debajo de sus títulos: el borde del medio no
    /// lo atraviesa, así que no se parte.
    #[test]
    fn a_label_across_columns_is_its_own_row() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 300.0, y1: 60.0 };
        let strokes = vec![h(0.0, 300.0, 0.0), h(0.0, 300.0, 60.0), v(0.0, 0.0, 60.0), v(300.0, 0.0, 60.0), v(150.0, 0.0, 22.0)];
        let lines = vec![line(&[("Suscripto", 40.0), ("Integrado", 190.0)], 14.0), line(&[("(miles", 120.0), ("de", 152.0), ("$)", 166.0)], 34.0)];
        let g = read(bbox, &lines, &strokes, Rows::Bands).unwrap().remove(0);
        let all: Vec<Vec<String>> = g.header.iter().chain(g.rows.iter().map(|r| &r.cells)).map(|c| texts(c)).collect();
        assert_eq!(all, [vec!["Suscripto".to_string(), "Integrado".into()], vec!["(miles de $)×2".to_string(), "·".into()]]);
    }

    /// Dos filas de valores sin etiqueta y sin raya entre ellas: por franjas son una fila
    /// (un solo registro), renglón por renglón son dos.
    #[test]
    fn value_rows_without_label_split_by_lines() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 300.0, y1: 40.0 };
        let strokes = vec![h(0.0, 300.0, 0.0), h(0.0, 300.0, 40.0), v(0.0, 0.0, 40.0), v(150.0, 0.0, 40.0), v(300.0, 0.0, 40.0)];
        let lines = vec![line(&[("Total", 10.0), ("699.072", 200.0)], 14.0), line(&[("757.448", 200.0)], 28.0)];
        assert_eq!(read(bbox, &lines, &strokes, Rows::Bands).unwrap()[0].rows.len(), 1);
        assert_eq!(read(bbox, &lines, &strokes, Rows::Lines).unwrap()[0].rows.len(), 2);
    }

    /// Dos tablas apiladas en un mismo marco: el borde del medio se corta en el blanco entre
    /// ellas, así que salen dos grillas.
    #[test]
    fn stacked_tables_split_where_the_borders_stop() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 300.0, y1: 90.0 };
        let mut strokes = vec![h(0.0, 300.0, 0.0), h(0.0, 300.0, 30.0), h(0.0, 300.0, 60.0), h(0.0, 300.0, 90.0), v(0.0, 0.0, 30.0), v(0.0, 60.0, 90.0), v(300.0, 0.0, 30.0), v(300.0, 60.0, 90.0)];
        strokes.extend([v(150.0, 0.0, 30.0), v(150.0, 60.0, 90.0)]);
        let lines = vec![line(&[("Caja", 10.0), ("1.000", 200.0)], 20.0), line(&[("Bancos", 10.0), ("2.000", 200.0)], 80.0)];
        let gs = read(bbox, &lines, &strokes, Rows::Bands).unwrap();
        assert_eq!(gs.len(), 2);
        assert_eq!(texts(&gs[1].rows[0].cells), ["Bancos", "2.000"]);
    }

    /// Una doble raya antes de los totales corta los bordes verticales un par de puntos: no es
    /// otra tabla.
    #[test]
    fn a_double_rule_does_not_split_the_table() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 300.0, y1: 60.0 };
        let mut strokes = vec![h(0.0, 300.0, 0.0), h(0.0, 300.0, 30.0), h(0.0, 300.0, 33.0), h(0.0, 300.0, 60.0)];
        strokes.extend([v(0.0, 0.0, 30.0), v(0.0, 33.0, 60.0), v(150.0, 0.0, 30.0), v(150.0, 33.0, 60.0), v(300.0, 0.0, 30.0), v(300.0, 33.0, 60.0)]);
        let lines = vec![line(&[("Caja", 10.0), ("1.000", 200.0)], 20.0), line(&[("Totales", 10.0), ("2.000", 200.0)], 50.0)];
        let gs = read(bbox, &lines, &strokes, Rows::Bands).unwrap();
        assert_eq!(gs.len(), 1);
        assert_eq!(gs[0].rows.len(), 2);
    }

    #[test]
    fn a_box_without_inner_borders_is_not_a_grid() {
        let bbox = BBox { x0: 0.0, y0: 0.0, x1: 300.0, y1: 60.0 };
        let strokes = vec![h(0.0, 300.0, 0.0), h(0.0, 300.0, 60.0), v(0.0, 0.0, 60.0), v(300.0, 0.0, 60.0)];
        assert!(read(bbox, &[line(&[("Nota", 10.0)], 20.0)], &strokes, Rows::Bands).is_none());
    }
}

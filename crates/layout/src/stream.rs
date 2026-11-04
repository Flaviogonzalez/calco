//! Líneas → tabla por los canales en blanco, sin bordes ni números que anclen las columnas:
//! como el modo "stream" de Tabula o Camelot. Lee igual columnas alineadas a la derecha,
//! centradas o de texto, que la lectura por números (`table`) parte o no ve.
//!
//! Reglas (todas geométricas):
//!   1. Frases: palabras a menos de `GAP` × tamaño (`VALUE_GAP` entre dos cantidades). Un renglón de tabla tiene dos frases o
//!      más y alguna después de la primera es un valor (una cantidad, con símbolos o rellenos
//!      alrededor): un valor solo al principio es la llamada de una nota.
//!   2. Cuerpo: desde un renglón de tabla, hacia abajo de a uno mientras los renglones sigan
//!      cerca (`NEAR` × tamaño; en un marco, todos; tras el aire entre secciones, hasta
//!      `BRIDGE` si en el medio solo hay etiquetas y los valores siguen en los mismos bordes),
//!      con los canales de lo ya tomado. Un renglón que no es de tabla y cruza un canal es prosa, y uno sin
//!      etiqueta ni cantidades sobre las columnas de valores es la cabecera de otra tabla: ahí
//!      termina. Hacen falta dos renglones de tabla, o uno con dos valores o más.
//!   3. Columnas: los canales son las franjas verticales de `GUTTER` × tamaño o más donde
//!      (casi) ningún renglón de tabla tiene tinta (`NARROW` entre valores); las columnas, lo que queda entre ellos.
//!      La primera es la de etiquetas. Una columna es centrada si sus celdas varían menos por
//!      el centro que por el borde derecho.
//!   4. Filas: renglones seguidos, más pegados que `TIGHT` × el paso típico entre renglones
//!      con valores y con valores en columnas distintas, son una fila (una etiqueta de varios
//!      renglones, valores centrados en altura). Una etiqueta pegada a la fila de abajo, que
//!      choca con la de arriba, empieza la de abajo.
//!   5. Cabecera: hacia arriba, pasando hasta `LOOSE` etiquetas sueltas (títulos de sección,
//!      que son filas si arriba hay cabecera), renglones que tocan alguna columna de valores, cerca del cuerpo
//!      (`HEAD` × tamaño) y apretados entre sí (`HEAD_LINES`), que no son prosa (empiezan a la
//!      izquierda de la tabla, o una frase cruza canales y ocupa más de `PROSE` del ancho).
//!      Sus renglones se juntan en una fila mientras no choquen con una celda que abarca
//!      columnas; dos celdas de una columna se apilan (un rótulo de varios renglones).
//!   6. Las columnas sin celdas se descartan.

use crate::table::{Column, Grid, GridCell, GridRow, is_filler, prune_empty_columns};
use crate::words::{Line, Word, union};
use ir::{BBox, RowFormat, Stroke};
use std::ops::Range;

/// Aire entre frases, × tamaño.
const GAP: f32 = 0.8;
/// Aire entre dos cantidades que las separa, × tamaño.
const VALUE_GAP: f32 = 0.2;
/// Ancho mínimo de un canal, × tamaño.
const GUTTER: f32 = 0.4;
/// Ancho mínimo de un canal entre valores, × tamaño: columnas de importes apretadas.
const NARROW: f32 = 0.2;
/// Franjas por punto al buscar canales.
const RES: f32 = 2.0;
/// Paso máximo entre renglones del cuerpo, × tamaño.
const NEAR: f32 = 3.0;
/// Hasta dónde sigue una tabla después del aire entre secciones, × tamaño.
const BRIDGE: f32 = 8.0;
/// Bordes derechos alineados: a menos de esto, en puntos.
const ALIGNED: f32 = 3.0;
/// Paso máximo de la cabecera al cuerpo, × tamaño.
const HEAD: f32 = 3.0;
/// Paso máximo entre renglones de la cabecera, × tamaño: van apretados; un renglón separado
/// por aire es un título o un párrafo.
const HEAD_LINES: f32 = 1.6;
/// Renglones de una misma fila: más pegados que esto × el paso típico.
const TIGHT: f32 = 0.8;
/// Cuántas etiquetas sueltas puede haber entre la cabecera y el primer renglón con valores.
const LOOSE: usize = 3;
/// Una frase que cruza canales y ocupa más que esto del ancho de la tabla es prosa.
const PROSE: f32 = 0.6;

/// Una celda de un renglón: columna, cuántas abarca y sus palabras.
type Cell = (usize, usize, Vec<Word>);

/// El aire que separa dos frases: `GAP` × tamaño, o `VALUE_GAP` entre dos cantidades (columnas
/// de importes apretadas; dentro de una cantidad no hay espacios). Un relleno junto a un número
/// ("- 6 -", "$1 – 1 voto") sigue la regla general.
fn gap(a: &Word, b: &Word) -> f32 {
    (if is_quantity(a) && is_quantity(b) { VALUE_GAP } else { GAP }) * a.size.max(b.size)
}

fn phrases(l: &Line) -> Vec<Vec<&Word>> {
    let mut out: Vec<Vec<&Word>> = Vec::new();
    for w in &l.words {
        match out.last_mut() {
            Some(p) if w.bbox.x0 - p.last().unwrap().bbox.x1 < gap(p.last().unwrap(), w) => p.push(w),
            _ => out.push(vec![w]),
        }
    }
    out
}

fn is_quantity(w: &Word) -> bool {
    ir::token::is_quantity(&w.text)
}

/// Una frase que es un valor: alguna cantidad, y el resto rellenos o símbolos ("$", "%").
fn is_value(p: &[&Word]) -> bool {
    p.iter().any(|w| is_quantity(w) || is_filler(w)) && p.iter().all(|w| is_quantity(w) || is_filler(w) || !w.text.chars().any(char::is_alphabetic))
}

/// Un año suelto ("2026"): en una fila de datos, una cantidad así llevaría separador.
fn is_year(w: &Word) -> bool {
    w.text.len() == 4 && w.text.chars().all(|c| c.is_ascii_digit()) && matches!(&w.text[..2], "19" | "20")
}

/// Un renglón sin etiqueta cuyos únicos valores son años es una cabecera.
fn years_only(ps: &[Vec<&Word>]) -> bool {
    ps.iter().all(|p| p.iter().all(|w| is_year(w) || !w.text.chars().any(char::is_alphanumeric)))
}

/// Un renglón de tabla: dos frases o más con algún valor después de la primera (o todas
/// valores). Un valor solo al principio, seguido de texto, es la llamada de una nota ("(1)
/// Netos de…") o un ítem numerado.
fn row_line(l: &Line) -> bool {
    let ps = phrases(l);
    ps.len() >= 2 && (ps[1..].iter().any(|p| is_value(p)) || ps.iter().all(|p| is_value(p))) && !years_only(&ps)
}

/// Un renglón con dos valores o más: alcanza solo para una tabla de una fila (un total que
/// sigue de la hoja anterior).
fn several_values(l: &Line) -> bool {
    phrases(l).iter().filter(|p| is_value(p)).count() >= 2
}

fn extent(p: &[&Word]) -> (f32, f32) {
    (p.iter().map(|w| w.bbox.x0).fold(f32::MAX, f32::min), p.iter().map(|w| w.bbox.x1).fold(f32::MIN, f32::max))
}

/// Los canales de un grupo de renglones: franjas de `GUTTER` × tamaño o más sin tinta en
/// (casi) ninguno, como (desde, hasta).
fn gutters(rows: &[&Line], size: f32) -> Vec<(f32, f32)> {
    let words = || rows.iter().flat_map(|l| l.words.iter());
    let x0 = words().map(|w| w.bbox.x0).fold(f32::MAX, f32::min);
    let x1 = words().map(|w| w.bbox.x1).fold(f32::MIN, f32::max);
    if x1 <= x0 {
        return vec![];
    }
    // Franjas de medio punto: [k, k + 1) / RES desde x0.
    let bin = |x: f32| ((x - x0) * RES).max(0.0);
    let n = bin(x1).ceil() as usize + 1;
    let mut count = vec![0usize; n];
    for l in rows {
        let mut inked = vec![false; n];
        for w in &l.words {
            let (a, z) = (bin(w.bbox.x0).floor() as usize, (bin(w.bbox.x1).ceil() as usize).saturating_sub(1).min(n - 1));
            inked[a..=z.max(a)].iter_mut().for_each(|b| *b = true);
        }
        count.iter_mut().zip(inked).for_each(|(c, i)| *c += i as usize);
    }
    // Uno de cada diez renglones (redondeado: desde cinco, uno) puede cruzarlos: un total en
    // negrita con los importes casi pegados.
    let allowed = (rows.len() + 5) / 10;
    // Un canal angosto vale entre valores: en cada renglón con tinta a los dos lados, uno de
    // los vecinos es una cantidad o un relleno (dos importes nunca comparten celda).
    let between_values = |from: f32, to: f32| {
        rows.iter().all(|l| {
            let left = l.words.iter().filter(|w| w.bbox.x1 <= from + 0.5).max_by(|a, b| a.bbox.x1.total_cmp(&b.bbox.x1));
            let right = l.words.iter().filter(|w| w.bbox.x0 >= to - 0.5).min_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
            let value = |w: &Word| is_quantity(w) || is_filler(w);
            match (left, right) {
                (Some(a), Some(b)) => value(a) || value(b),
                _ => true,
            }
        })
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if count[i] <= allowed {
            let j = (i..n).find(|&j| count[j] > allowed).unwrap_or(n);
            let (from, to) = (x0 + i as f32 / RES, x0 + j as f32 / RES);
            let width = to - from;
            if i > 0 && j < n && (width >= GUTTER * size || (width >= NARROW * size && between_values(from, to))) {
                out.push((from, to));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Las celdas de un renglón: cada frase en las columnas que toca (más de un 15 % de su ancho),
/// con `bounds` los límites entre columnas.
fn place(l: &Line, bounds: &[f32]) -> Vec<Cell> {
    let n = bounds.len() + 1;
    let mut out: Vec<Cell> = Vec::new();
    for p in phrases(l) {
        let (x0, x1) = extent(&p);
        let touches = |c: usize| {
            let lo = if c == 0 { f32::MIN } else { bounds[c - 1] };
            let hi = if c + 1 == n { f32::MAX } else { bounds[c] };
            x1.min(hi) - x0.max(lo) > (0.15 * (x1 - x0)).max(1.0)
        };
        let covered: Vec<usize> = (0..n).filter(|&c| touches(c)).collect();
        let (first, last) = match (covered.first(), covered.last()) {
            (Some(&a), Some(&z)) => (a, z),
            // Una frase angosta justo sobre un límite: la columna de su centro.
            _ => {
                let c = bounds.iter().filter(|&&b| b < (x0 + x1) / 2.0).count();
                (c, c)
            }
        };
        let words: Vec<Word> = p.into_iter().cloned().collect();
        match out.iter_mut().find(|c| c.0 == first) {
            Some(c) => {
                c.1 = c.1.max(last - first + 1);
                c.2.extend(words);
            }
            None => out.push((first, last - first + 1, words)),
        }
    }
    out
}

/// Las columnas que ocupan las celdas, con si alguna abarca varias.
fn occupied(cells: &[Cell]) -> Vec<(usize, bool)> {
    cells.iter().flat_map(|(c, span, _)| (*c..c + span).map(move |k| (k, *span > 1))).collect()
}

fn valued(cells: &[Cell]) -> bool {
    let years = cells.iter().all(|(_, _, ws)| ws.iter().all(|w| is_year(w) || !w.text.chars().any(char::is_alphanumeric)));
    !years && cells.iter().any(|(c, _, ws)| *c > 0 && ws.iter().any(is_quantity))
}

/// Un intento de tabla, para depurar: desde qué renglón, hasta cuál llegó el cuerpo, cuántos
/// renglones de tabla tuvo, sus canales y en qué terminó.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Attempt {
    pub first: String,
    pub last: String,
    pub rows: usize,
    pub gutters: Vec<(f32, f32)>,
    /// La caja de los renglones que tomó el cuerpo.
    pub bbox: BBox,
    /// `table` (con cuántas filas y columnas), o por qué no: `one_row`, `no_gutters`,
    /// `no_values`.
    pub outcome: String,
}

/// La primera tabla de `lines`, con el rango de líneas que ocupa. `framed`: los renglones son
/// los de un marco, que ya dice qué va junto; el aire entre ellos no corta la tabla.
pub(crate) fn detect(lines: &[Line], strokes: &[Stroke], framed: bool) -> Option<(Range<usize>, Grid)> {
    detect_traced(lines, strokes, framed, &mut Vec::new())
}

/// Como [`detect`], sumando cada intento a `trace`.
pub(crate) fn detect_traced(lines: &[Line], strokes: &[Stroke], framed: bool, trace: &mut Vec<Attempt>) -> Option<(Range<usize>, Grid)> {
    let mut from = 0;
    while let Some(k) = lines[from..].iter().position(row_line) {
        let mut attempt = Attempt { first: crate::inspect::text(&lines[from + k]), ..Attempt::default() };
        let found = build(lines, from + k, strokes, framed, &mut attempt);
        if let Some((range, g)) = &found {
            attempt.outcome = format!("table: renglones {}..{}, {} filas de cabecera, {} de datos, {} columnas", range.start, range.end, g.header.len(), g.rows.len(), g.ncols());
        }
        trace.push(attempt);
        if found.is_some() {
            return found;
        }
        from += k + 1;
    }
    None
}

fn build(lines: &[Line], first: usize, strokes: &[Stroke], framed: bool, trace: &mut Attempt) -> Option<(Range<usize>, Grid)> {
    let size = lines[first].size();
    let near = |a: &Line, b: &Line, k: f32| b.baseline - a.baseline <= k * a.size().max(b.size());
    // 2. Cuerpo: renglón por renglón mientras sigan cerca. Los canales son los de los renglones
    // de tabla ya tomados; un renglón que no es de tabla y cruza uno de ellos (prosa) o es la
    // cabecera de otra tabla termina el cuerpo.
    let mut rows: Vec<&Line> = vec![&lines[first]];
    let mut gs = gutters(&rows, size);
    let mut end = first;
    // Las secciones de un balance: después del aire, etiquetas o títulos a la izquierda de los
    // valores y un renglón de tabla con sus valores en los mismos bordes derechos.
    let bridge = |end: usize, rows: &[&Line], gs: &[(f32, f32)]| {
        let Some(&(label_end, _)) = gs.first() else { return false };
        let rights: Vec<f32> = rows.iter().flat_map(|l| phrases(l).into_iter().filter(|p| is_value(p)).map(|p| extent(&p).1)).collect();
        let Some(m) = (end + 1..lines.len()).take_while(|&k| lines[k].baseline - lines[end].baseline <= BRIDGE * size).find(|&k| row_line(&lines[k])) else { return false };
        let labels = lines[end + 1..m].iter().all(|l| l.bbox().x1 <= label_end + 1.0);
        let aligned = phrases(&lines[m]).iter().filter(|p| is_value(p)).all(|p| rights.iter().any(|r| (r - extent(p).1).abs() <= ALIGNED));
        labels && aligned
    };
    while end + 1 < lines.len() && (framed || near(&lines[end], &lines[end + 1], NEAR) || bridge(end, &rows, &gs)) {
        let l = &lines[end + 1];
        if row_line(l) {
            rows.push(l);
            gs = gutters(&rows, size);
        } else {
            // Cruza un canal: una frase que lo atraviesa de borde a borde (una etiqueta larga
            // que entra en el canal sin llegar a los valores, no).
            let crosses = phrases(l).iter().any(|p| {
                let (x0, x1) = extent(p);
                gs.iter().any(|g| x0 < g.0 && x1 > g.1)
            });
            // La cabecera de otra tabla: sin etiqueta, solo sobre columnas de valores y sin
            // cantidades (fechas, años, rótulos).
            let bounds: Vec<f32> = gs.iter().map(|g| (g.0 + g.1) / 2.0).collect();
            let cs = place(l, &bounds);
            let header = !cs.is_empty() && cs.iter().all(|c| c.0 > 0 && !c.2.iter().any(|w| is_quantity(w) && !is_year(w)));
            if crosses || header {
                break;
            }
        }
        end += 1;
    }
    trace.rows = rows.len();
    trace.last = crate::inspect::text(&lines[end]);
    trace.bbox = union(lines[first..=end].iter().map(Line::bbox));
    trace.gutters = gs.clone();
    if rows.len() < 2 && !several_values(&lines[first]) {
        trace.outcome = "one_row".into();
        return None;
    }
    let bounds: Vec<f32> = gs.iter().map(|g| (g.0 + g.1) / 2.0).collect();
    if bounds.is_empty() {
        trace.outcome = "no_gutters".into();
        return None;
    }
    let ncols = bounds.len() + 1;
    let cells: Vec<Vec<Cell>> = lines.iter().map(|l| place(l, &bounds)).collect();
    let body_valued = |i: usize| valued(&cells[i]);
    // Hace falta una columna de valores con dos renglones o más.
    let value_rows = (first..=end).filter(|&i| body_valued(i)).count();
    if value_rows < 2 && !(value_rows == 1 && several_values(&lines[first])) {
        trace.outcome = "no_values".into();
        return None;
    }

    // El paso típico entre renglones con valores seguidos.
    let valued_lines: Vec<usize> = (first..=end).filter(|&i| body_valued(i)).collect();
    let mut steps: Vec<f32> = valued_lines.windows(2).map(|w| lines[w[1]].baseline - lines[w[0]].baseline).collect();
    steps.sort_by(f32::total_cmp);
    let typical = steps.get(steps.len() / 2).copied().unwrap_or(2.0 * size);
    let tight = |a: usize, b: usize| {
        let (la, lb) = (lines[a].bbox(), lines[b].bbox());
        lines[b].baseline - lines[a].baseline < TIGHT * typical || lb.y0 < la.y1 - 0.5
    };
    // Las etiquetas sueltas del final, salvo que sigan pegadas a la última fila. Un renglón de
    // rellenos ("-  -", un control) es de datos.
    let filled = |i: usize| cells[i].iter().any(|(c, _, ws)| *c > 0 && ws.iter().any(|w| is_quantity(w) || is_filler(w)));
    while end > first && !filled(end) && !tight(end - 1, end) && !framed {
        end -= 1;
    }

    let table_box = union(lines[first..=end].iter().map(Line::bbox));
    let width = table_box.width().max(1.0);
    let prose = |i: usize| {
        let l = &lines[i];
        let wide = l.bbox().x0 < table_box.x0 - 2.0 * size;
        wide || cells[i].iter().any(|(_, span, ws)| *span > 1 && union(ws.iter().map(|w| w.bbox)).width() > PROSE * width)
    };

    // 5. Hacia arriba: etiquetas pegadas al primer renglón (una etiqueta partida, del cuerpo),
    // etiquetas sueltas (títulos de sección) y la cabecera. Las sueltas son filas solo si hay
    // cabecera arriba; si no, quedan afuera.
    let only_label = |i: usize| cells[i].iter().all(|c| c.0 == 0 && c.1 == 1);
    let mut body_start = first;
    while body_start > 0 && only_label(body_start - 1) && tight(body_start - 1, body_start) && !prose(body_start - 1) {
        body_start -= 1;
    }
    let mut loose = body_start;
    while loose > 0 && body_start - loose < LOOSE && only_label(loose - 1) && near(&lines[loose - 1], &lines[loose], HEAD) && !prose(loose - 1) {
        loose -= 1;
    }
    let mut start = loose;
    while start > 0 {
        let i = start - 1;
        let reach = if start == loose { HEAD } else { HEAD_LINES };
        if !near(&lines[i], &lines[start], reach) || prose(i) || only_label(i) || body_valued(i) {
            break;
        }
        start = i;
    }
    if start < loose {
        body_start = loose;
    } else {
        start = body_start;
    }

    // Cabecera: renglones juntos mientras no choquen con una celda que abarca columnas.
    let mut header: Vec<Vec<Cell>> = Vec::new();
    for fresh in cells[start..body_start].iter().cloned() {
        let clash = header.last().is_some_and(|row| {
            let (a, b) = (occupied(row), occupied(&fresh));
            a.iter().any(|(c, sa)| b.iter().any(|(d, sb)| c == d && (*sa || *sb)))
        });
        match header.last_mut() {
            Some(row) if !clash => merge(row, fresh),
            _ => header.push(fresh),
        }
    }

    // 4. Filas del cuerpo.
    let values_of = |cs: &[Cell]| -> Vec<usize> { occupied(cs).into_iter().map(|(c, _)| c).filter(|&c| c > 0).collect() };
    let mut groups: Vec<(Vec<usize>, Vec<Cell>)> = Vec::new();
    for i in body_start..=end {
        let joins = match groups.last() {
            Some((members, row)) => {
                let prev = *members.last().unwrap();
                let clash = |cs: &[Cell]| values_of(row).iter().any(|c| values_of(cs).contains(c));
                // Una etiqueta pegada a un renglón de abajo que choca con esta fila empieza la
                // fila de abajo.
                let starts_next = !valued(&cells[i]) && i < end && tight(i, i + 1) && clash(&cells[i + 1]);
                tight(prev, i) && !clash(&cells[i]) && !starts_next
            }
            None => false,
        };
        match groups.last_mut() {
            Some((members, row)) if joins => {
                members.push(i);
                merge(row, cells[i].clone());
            }
            _ => groups.push((vec![i], cells[i].clone())),
        }
    }

    // 3. Columnas de valores: su tinta en el cuerpo y cómo se alinean.
    let mut columns: Vec<Column> = Vec::with_capacity(ncols - 1);
    for c in 1..ncols {
        let ws: Vec<BBox> = groups.iter().flat_map(|(_, row)| row.iter().filter(|x| x.0 == c && x.1 == 1)).map(|x| union(x.2.iter().map(|w| w.bbox))).collect();
        let (lo, hi) = (bounds[c - 1], bounds.get(c).copied().unwrap_or(table_box.x1));
        if ws.is_empty() {
            columns.push(Column { left: lo, right: hi, center: None });
            continue;
        }
        let spread = |f: &dyn Fn(&BBox) -> f32| ws.iter().map(f).fold(f32::MIN, f32::max) - ws.iter().map(f).fold(f32::MAX, f32::min);
        let mid = |b: &BBox| (b.x0 + b.x1) / 2.0;
        let centred = spread(&mid) + 1.0 < spread(&|b: &BBox| b.x1);
        let left = ws.iter().map(|b| b.x0).fold(f32::MAX, f32::min);
        let right = ws.iter().map(|b| b.x1).fold(f32::MIN, f32::max);
        columns.push(Column { left, right, center: centred.then(|| ws.iter().map(mid).sum::<f32>() / ws.len() as f32) });
    }

    // Rayas entre filas, con los tramos colineales unidos.
    let mut segs: Vec<BBox> = strokes.iter().filter(|s| s.horizontal).map(|s| s.bbox).filter(|b| b.x1 > table_box.x0 && b.x0 < table_box.x1).collect();
    segs.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    let mut ys: Vec<f32> = segs.iter().map(|b| b.y0).collect();
    ys.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    let rules_between = |top: f32, bottom: f32| ys.iter().filter(|&&y| y > top && y < bottom).count().min(u8::MAX as usize) as u8;

    // Niveles de sangría de las etiquetas.
    let label_x = |row: &[Cell]| row.iter().find(|c| c.0 == 0).and_then(|c| c.2.iter().map(|w| w.bbox.x0).reduce(f32::min));
    let mut xs: Vec<f32> = groups.iter().filter_map(|(_, row)| label_x(row)).collect();
    xs.sort_by(f32::total_cmp);
    let mut levels: Vec<f32> = Vec::new();
    for x in xs {
        if levels.last().is_none_or(|&l| x - l > 2.5) {
            levels.push(x);
        }
    }

    // Una celda que abarca columnas se achica hasta la próxima ocupada: las celdas no se pisan.
    let to_cells = |row: &[Cell]| -> Vec<Option<GridCell>> {
        let mut out: Vec<Option<GridCell>> = vec![None; ncols];
        let mut sorted: Vec<&Cell> = row.iter().collect();
        sorted.sort_by_key(|x| x.0);
        for (k, (c, span, ws)) in sorted.iter().map(|x| (x.0, x.1, &x.2)).enumerate() {
            let next = sorted.get(k + 1).map_or(ncols, |x| x.0);
            out[c] = Some(GridCell { words: ws.clone(), span: span.min(next - c).max(1) as u16 });
        }
        out
    };
    let centre = |members: &[usize]| {
        let (a, z) = (lines[members[0]].bbox(), lines[*members.last().unwrap()].bbox());
        (a.y0 + z.y1) / 2.0
    };
    let mut prev = lines[body_start].bbox().y0 - 2.0;
    let mut rows: Vec<GridRow> = Vec::new();
    for (members, row) in &groups {
        let label: Vec<&Word> = row.iter().filter(|c| c.0 == 0).flat_map(|c| c.2.iter()).collect();
        let indent = label_x(row).map_or(0, |x| levels.iter().rposition(|&l| x >= l - 0.5).unwrap_or(0));
        let here = centre(members);
        rows.push(GridRow { cells: to_cells(row), format: RowFormat { bold: !label.is_empty() && label.iter().all(|w| w.bold), indent: indent.min(u8::MAX as usize) as u8, rules_above: rules_between(prev, here) } });
        prev = here;
    }
    let rules_below = rules_between(prev, prev + typical);
    let mut grid = Grid { columns, header: header.iter().map(|r| to_cells(r)).collect(), rows, rules_below, bbox: union(lines[start..=end].iter().map(Line::bbox)) };
    prune_empty_columns(&mut grid);
    Some((start..end + 1, grid))
}

/// Suma las celdas de un renglón a una fila: en la misma columna, las palabras se apilan.
fn merge(row: &mut Vec<Cell>, cells: Vec<Cell>) {
    for (c, span, ws) in cells {
        match row.iter_mut().find(|x| x.0 == c) {
            Some(x) => {
                x.1 = x.1.max(span);
                x.2.extend(ws);
            }
            None => row.push((c, span, ws)),
        }
    }
    row.sort_by_key(|x| x.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x0: f32, baseline: f32) -> Word {
        let w = 5.0 * text.chars().count() as f32;
        Word { text: text.into(), bbox: BBox { x0, y0: baseline - 8.0, x1: x0 + w, y1: baseline }, size: 8.0, bold: false, italic: false, confidence: None, font: "Arial".into(), color: [0, 0, 0], segs: vec![] }
    }

    /// Un renglón con frases: cada frase, sus palabras a un espacio.
    fn line(phrases: &[(&str, f32)], baseline: f32) -> Line {
        let mut words = Vec::new();
        for (p, x) in phrases {
            let mut at = *x;
            for t in p.split(' ') {
                let w = word(t, at, baseline);
                at = w.bbox.x1 + 2.0;
                words.push(w);
            }
        }
        Line { baseline, words }
    }

    fn texts(cells: &[Option<GridCell>]) -> Vec<String> {
        cells.iter().map(|c| c.as_ref().map_or("·".into(), |c| format!("{}{}", c.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), if c.span > 1 { format!("×{}", c.span) } else { String::new() }))).collect()
    }

    /// Valores centrados de distinto ancho: una sola columna, no una por cada borde derecho.
    #[test]
    fn centred_values_are_one_column() {
        let lines = vec![
            line(&[("Tramo", 10.0), ("Tasa", 205.0)], 10.0),
            line(&[("Primero", 10.0), ("133.515", 200.0), ("25%", 300.0)], 24.0),
            line(&[("Segundo", 10.0), ("1.335.142", 195.0), ("30%", 300.0)], 38.0),
            line(&[("Tercero", 10.0), ("-", 215.0), ("35%", 300.0)], 52.0),
        ];
        let (range, g) = detect(&lines, &[], false).unwrap();
        assert_eq!(range, 0..4);
        assert_eq!(g.ncols(), 3);
        assert_eq!(texts(&g.header[0]), ["Tramo", "Tasa", "·"]);
        assert_eq!(texts(&g.rows[1].cells), ["Segundo", "1.335.142", "30%"]);
        assert!(g.columns[0].center.is_some());
    }

    /// Una etiqueta de dos renglones con los importes centrados en altura: una fila.
    #[test]
    fn a_label_around_its_values_is_one_row() {
        let lines = vec![
            line(&[("Caja", 10.0), ("1.000", 200.0), ("2.000", 300.0)], 10.0),
            line(&[("Bancos", 10.0), ("3.000", 200.0), ("4.000", 300.0)], 30.0),
            line(&[("Total de", 10.0)], 46.0),
            line(&[("4.000", 200.0), ("6.000", 300.0)], 51.0),
            line(&[("financiaciones", 10.0)], 56.0),
        ];
        let (_, g) = detect(&lines, &[], false).unwrap();
        assert_eq!(g.rows.len(), 3);
        assert_eq!(texts(&g.rows[2].cells), ["Total de financiaciones", "4.000", "6.000"]);
    }

    /// La prosa de arriba no es cabecera, aunque esté cerca.
    #[test]
    fn prose_above_is_not_header() {
        let lines = vec![
            line(&[("Para los ejercicios fiscales iniciados desde el primero", 10.0)], 0.0),
            line(&[("Desde", 10.0), ("Tasa", 205.0)], 14.0),
            line(&[("Primero", 10.0), ("133.515", 200.0)], 28.0),
            line(&[("Segundo", 10.0), ("1.335.142", 195.0)], 42.0),
        ];
        let (range, g) = detect(&lines, &[], false).unwrap();
        assert_eq!(range, 1..4);
        assert_eq!(g.header.len(), 1);
    }

    /// Una cabecera agrupada sobre dos columnas, con los rótulos de las otras a media altura:
    /// el grupo y los rótulos sueltos van en una fila, las subcolumnas en otra.
    #[test]
    fn grouped_header_keeps_its_two_rows() {
        let lines = vec![
            line(&[("Ganancia acumulada", 60.0)], 10.0),
            line(&[("Tasa", 250.0)], 15.0),
            line(&[("Desde", 30.0), ("Hasta", 130.0)], 20.0),
            line(&[("-", 40.0), ("133.515", 130.0), ("25%", 250.0)], 34.0),
            line(&[("133.515", 30.0), ("1.335.142", 125.0), ("30%", 250.0)], 48.0),
        ];
        let (_, g) = detect(&lines, &[], false).unwrap();
        assert_eq!(g.header.len(), 2);
        assert_eq!(texts(&g.header[0]), ["Ganancia acumulada×2", "·", "Tasa"]);
        assert_eq!(texts(&g.header[1]), ["Desde", "Hasta", "·"]);
    }

    /// Un título de sección entre la cabecera y los valores: la cabecera se encuentra igual y el
    /// título es una fila.
    #[test]
    fn a_section_label_does_not_hide_the_header() {
        let lines = vec![
            line(&[("2026", 200.0), ("2025", 300.0)], 10.0),
            line(&[("Activo", 10.0)], 24.0),
            line(&[("Caja", 10.0), ("1.000", 200.0), ("2.000", 300.0)], 38.0),
            line(&[("Bancos", 10.0), ("3.000", 200.0), ("4.000", 300.0)], 52.0),
        ];
        let (range, g) = detect(&lines, &[], false).unwrap();
        assert_eq!(range, 0..4);
        assert_eq!(texts(&g.header[0]), ["·", "2026", "2025"]);
        assert_eq!(texts(&g.rows[0].cells), ["Activo", "·", "·"]);
    }

    /// Dos tablas seguidas: la cabecera de fechas de la segunda termina la primera.
    #[test]
    fn the_next_header_ends_the_table() {
        let lines = vec![
            line(&[("Caja", 10.0), ("1.000", 200.0), ("2.000", 300.0)], 10.0),
            line(&[("Bancos", 10.0), ("3.000", 200.0), ("4.000", 300.0)], 24.0),
            line(&[("30/06/2026", 180.0), ("30/06/2025", 280.0)], 44.0),
            line(&[("Ventas", 10.0), ("5.000", 200.0), ("6.000", 300.0)], 58.0),
            line(&[("Costos", 10.0), ("7.000", 200.0), ("8.000", 300.0)], 72.0),
        ];
        let (range, _) = detect(&lines, &[], false).unwrap();
        assert_eq!(range, 0..2);
        let (range, g) = detect(&lines[2..], &[], false).unwrap();
        assert_eq!(range, 0..3);
        assert_eq!(g.header.len(), 1);
    }

    /// Las notas al pie numeradas no son renglones de tabla: su texto no tapa los canales.
    #[test]
    fn footnotes_do_not_hide_the_gutters() {
        let lines = vec![
            line(&[("Caja", 10.0), ("1.000", 150.0), ("2.000", 250.0)], 10.0),
            line(&[("Bancos", 10.0), ("3.000", 150.0), ("4.000", 250.0)], 24.0),
            line(&[("Total", 10.0), ("4.000", 150.0), ("6.000", 250.0)], 38.0),
            line(&[("(1)", 10.0), ("Netos de efectivo y equivalentes por compras al contado", 30.0)], 52.0),
        ];
        let (range, g) = detect(&lines, &[], false).unwrap();
        assert_eq!(range, 0..3);
        assert_eq!(g.ncols(), 3);
    }

    /// Una etiqueta larga que entra en el canal sin llegar a los valores no corta la tabla.
    #[test]
    fn a_long_label_inside_the_gutter_does_not_end_the_table() {
        let lines = vec![
            line(&[("Caja", 10.0), ("1.000", 200.0), ("2.000", 300.0)], 10.0),
            line(&[("Bancos", 10.0), ("3.000", 200.0), ("4.000", 300.0)], 24.0),
            line(&[("Operaciones por ventas al contado", 10.0)], 38.0),
            line(&[("Otros", 10.0), ("5.000", 200.0), ("6.000", 300.0)], 52.0),
        ];
        let (range, g) = detect(&lines, &[], false).unwrap();
        assert_eq!(range, 0..4);
        assert_eq!(g.ncols(), 3);
    }

    /// Las secciones de un balance separadas por aire, con un título en el medio y los valores
    /// en los mismos bordes, son una tabla.
    #[test]
    fn balance_sections_stay_one_table() {
        let lines = vec![
            line(&[("Caja", 10.0), ("1.000", 200.0), ("2.000", 300.0)], 10.0),
            line(&[("Total del Activo", 10.0), ("3.000", 200.0), ("4.000", 300.0)], 24.0),
            line(&[("PASIVO", 10.0)], 52.0),
            line(&[("Deudas", 10.0), ("5.000", 200.0), ("6.000", 300.0)], 66.0),
            line(&[("Total del Pasivo", 10.0), ("7.000", 200.0), ("8.000", 300.0)], 80.0),
        ];
        let (range, g) = detect(&lines, &[], false).unwrap();
        assert_eq!(range, 0..5);
        assert_eq!(g.rows.len(), 5);
    }

    /// Un renglón de prosa que cruza los canales termina la tabla.
    #[test]
    fn prose_below_ends_the_table() {
        let lines = vec![
            line(&[("Caja", 10.0), ("1.000", 200.0)], 10.0),
            line(&[("Bancos", 10.0), ("3.000", 200.0)], 24.0),
            line(&[("La apertura de las financiaciones se encuentra detallada en el anexo", 10.0)], 38.0),
        ];
        let (range, _) = detect(&lines, &[], false).unwrap();
        assert_eq!(range, 0..2);
    }
}

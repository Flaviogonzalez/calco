//! Líneas → tabla con grilla, sin saber qué significa. Portado del spike.
//!
//! Reglas (todas geométricas):
//!   1. Columnas: bordes derechos de tokens numéricos que se repiten. Fuertes con 3 o más
//!      apariciones; débiles con 2, contando solo líneas que también tienen un número en una
//!      columna fuerte (la columna de notas). Un "182" suelto no abre columna.
//!   2. Región: desde la primera línea con un número en una columna, hacia arriba por
//!      etiquetas sueltas y después por la cabecera (palabras dentro de columnas), y hacia
//!      abajo mientras las líneas no crucen las columnas con texto corrido.
//!   3. Etiquetas partidas: una fila sin celdas se une con la siguiente si el salto vertical
//!      es menor que el interlineado típico de la tabla y arranca en el mismo x (o más
//!      adentro, con el mismo peso: sangría francesa). Una línea solo de etiqueta pegada a
//!      la fila anterior, que ya tenía celdas, es la continuación de esa etiqueta.
//!   4. Rayas: trazos horizontales entre el centro de una fila y el de la siguiente. Los
//!      segmentos colineales (Word parte cada borde por celda) cuentan como uno.
//!   5. Cabecera: cada frase se ubica en las columnas que cubre; si cubre varias, `span`.
//!   6. Las columnas que quedaron sin ninguna celda se descartan.

use crate::words::{Line, Word, union};
use ir::{BBox, RowFormat, Stroke};
use std::ops::Range;

/// Una celda de la grilla, con sus palabras: los tramos y el valor salen de ellas.
#[derive(Debug, Clone)]
pub struct GridCell {
    pub words: Vec<Word>,
    pub span: u16,
}

#[derive(Debug, Clone)]
pub struct GridRow {
    /// Una entrada por columna; `None` en lo vacío y en lo que cubre una celda con `span`.
    pub cells: Vec<Option<GridCell>>,
    pub format: RowFormat,
}

/// Una tabla detectada, antes de pasar al contrato.
#[derive(Debug, Clone)]
pub struct Grid {
    /// Las columnas de valores, de izquierda a derecha; la de etiquetas va antes de todas.
    pub columns: Vec<Column>,
    pub header: Vec<Vec<Option<GridCell>>>,
    pub rows: Vec<GridRow>,
    pub rules_below: u8,
    pub bbox: BBox,
}

impl Grid {
    pub fn ncols(&self) -> usize {
        self.columns.len() + 1
    }
}

/// Una columna de la grilla: dónde está y cómo se alinean sus números.
#[derive(Debug, Clone, Copy)]
pub struct Column {
    pub left: f32,
    pub right: f32,
    /// `Some(x)` si los números están centrados en x; `None` si están alineados a `right`.
    pub center: Option<f32>,
}

impl Column {
    fn hits(&self, w: &Word, tol: f32) -> bool {
        match self.center {
            None => (w.bbox.x1 - self.right).abs() <= tol,
            Some(c) => (mid(w) - c).abs() <= CENTER_TOL * tol,
        }
    }
}

/// Los centros varían más que los bordes: el ancho de los números se reparte a los dos lados.
const CENTER_TOL: f32 = 1.5;

fn mid(w: &Word) -> f32 {
    (w.bbox.x0 + w.bbox.x1) / 2.0
}

/// Agrupa posiciones (con la cantidad de valores aislados de su línea, y si es un número o
/// un relleno) y devuelve las que alcanzan para una columna fuerte. Una columna de rellenos
/// solos no cuenta.
fn strong_groups(mut hits: Vec<(f32, usize, bool)>, tol: f32) -> Vec<Vec<f32>> {
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut i = 0;
    while i < hits.len() {
        let j = hits[i..].iter().position(|h| h.0 - hits[i].0 > tol).map_or(hits.len(), |p| i + p);
        let group = &hits[i..j];
        let in_rows = group.iter().filter(|h| h.1 >= 2).count();
        let real = group.iter().any(|h| h.2);
        if real && (group.len() >= 3 || in_rows >= 2 || group.iter().any(|h| h.1 >= 3)) {
            out.push(group.iter().map(|h| h.0).collect());
        }
        i = j;
    }
    out
}

fn cluster(mut xs: Vec<f32>, tol: f32) -> Vec<(f32, usize)> {
    xs.sort_by(f32::total_cmp);
    let mut out = Vec::new();
    let mut i = 0;
    while i < xs.len() {
        let j = xs[i..].iter().position(|&r| r - xs[i] > tol).map_or(xs.len(), |p| i + p);
        out.push((xs[i..j].iter().sum::<f32>() / (j - i) as f32, j - i));
        i = j;
    }
    out
}

fn is_num(w: &Word) -> bool {
    ir::token::is_quantity(&w.text)
}

/// Relleno de una celda vacía: `-`, `--`, `-.-`, `—`.
pub(crate) fn is_filler(w: &Word) -> bool {
    w.text.chars().count() <= 4 && w.text.contains(['-', '–', '—']) && w.text.chars().all(|c| matches!(c, '-' | '–' | '—' | '.' | '_'))
}

/// Las palabras que cumplen `pred` y están separadas de sus vecinas: por más de 0,8 ×
/// tamaño de una palabra, o de 0,4 × tamaño de otro valor (columnas apretadas). Un número
/// pegado a sus palabras es parte de una oración ("al 30 de junio de 2026").
fn isolated(l: &Line, pred: fn(&Word) -> bool) -> impl Iterator<Item = &Word> {
    let ws = &l.words;
    let apart = |a: &Word, b: &Word| {
        let k = if (is_num(a) || is_filler(a)) && (is_num(b) || is_filler(b)) { 0.4 } else { 0.8 };
        b.bbox.x0 - a.bbox.x1 > k * a.size.max(b.size)
    };
    (0..ws.len())
        .filter(move |&i| pred(&ws[i]) && (i == 0 || apart(&ws[i - 1], &ws[i])) && (i + 1 == ws.len() || apart(&ws[i], &ws[i + 1])))
        .map(move |i| &ws[i])
}

fn isolated_nums(l: &Line) -> impl Iterator<Item = &Word> {
    isolated(l, is_num)
}

/// Números y rellenos: lo que marca una columna.
fn isolated_values(l: &Line) -> impl Iterator<Item = &Word> {
    isolated(l, |w| is_num(w) || is_filler(w))
}

fn cell<'a>(words: impl Iterator<Item = &'a Word>) -> GridCell {
    GridCell { words: words.cloned().collect(), span: 1 }
}

/// Columnas por el borde derecho de los números aislados, o por su centro si están
/// centrados. Una columna es fuerte con 3 apariciones, con 2 en filas que tienen varios
/// números, o con 1 en una fila de 3 o más números (una tabla de una sola fila). Una
/// columna por centro solo cuenta si sus números no forman ya una columna por la derecha:
/// números del mismo ancho alineados a la derecha también tienen el centro alineado. Las
/// débiles (2 apariciones, en filas que también tocan una fuerte) son la columna de notas.
fn columns(lines: &[Line], tol: f32) -> Vec<Column> {
    let nums: Vec<(&Word, usize)> = lines
        .iter()
        .flat_map(|l| {
            let n = isolated_values(l).count();
            isolated_values(l).map(move |w| (w, n))
        })
        .collect();
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let mut cols: Vec<Column> = strong_groups(nums.iter().map(|(w, n)| (w.bbox.x1, *n, is_num(w))).collect(), tol)
        .iter()
        .map(|g| Column { left: mean(g), right: mean(g), center: None })
        .collect();
    let by_right = cols.clone();
    for g in strong_groups(nums.iter().map(|(w, n)| (mid(w), *n, is_num(w))).collect(), CENTER_TOL * tol) {
        let c = Column { left: mean(&g), right: mean(&g), center: Some(mean(&g)) };
        let members: Vec<&Word> = nums.iter().map(|(w, _)| *w).filter(|w| c.hits(w, tol)).collect();
        let explained = members.iter().filter(|w| by_right.iter().any(|r| r.hits(w, tol))).count();
        if explained * 2 < members.len() {
            cols.push(c);
        }
    }
    if cols.is_empty() {
        return cols;
    }
    let strong = cols.clone();
    let on_strong = |w: &Word| strong.iter().any(|c| c.hits(w, tol));
    let weak_rights: Vec<f32> = lines
        .iter()
        .filter(|l| isolated_nums(l).any(on_strong))
        .flat_map(|l| isolated_nums(l).filter(|w| !on_strong(w)).map(|w| w.bbox.x1))
        .collect();
    cols.extend(cluster(weak_rights, tol).into_iter().filter(|c| c.1 >= 2).map(|c| Column { left: c.0, right: c.0, center: None }));
    // Extensión de cada columna: los números que caen en ella.
    for (w, _) in &nums {
        if let Some(c) = cols.iter_mut().find(|c| c.hits(w, tol)) {
            c.left = c.left.min(w.bbox.x0);
            if c.center.is_some() {
                c.right = c.right.max(w.bbox.x1);
            }
        }
    }
    cols.sort_by(|a, b| a.right.total_cmp(&b.right));
    cols
}

/// La primera tabla de `lines`, con el rango de líneas que ocupa. `tol` es la tolerancia de
/// alineación de columnas, en puntos.
///
/// Las columnas se calculan dos veces: primero con todas las líneas (o con `context`, si
/// viene), para encontrar la región, y después solo con las líneas de la región, para que
/// una tabla no herede las columnas de otra de la misma hoja. `context` son las líneas de la
/// hoja entera cuando `lines` es un fragmento (un marco): una tabla de una sola fila no
/// repite sus números, pero sus columnas son las de las tablas vecinas.
pub fn detect(lines: &[Line], context: Option<&[Line]>, strokes: &[Stroke], tol: f32) -> Option<(Range<usize>, Grid)> {
    let first = build(lines, &columns(context.unwrap_or(lines), tol), strokes, tol)?;
    let local = columns(&lines[first.0.clone()], tol);
    if local.is_empty() {
        return Some(first);
    }
    build(lines, &local, strokes, tol).or(Some(first))
}

fn build(lines: &[Line], cols: &[Column], strokes: &[Stroke], tol: f32) -> Option<(Range<usize>, Grid)> {
    if cols.is_empty() {
        return None;
    }
    let in_col = |w: &Word| cols.iter().position(|c| c.hits(w, tol));
    let first_col_left = cols.iter().map(|c| c.left).fold(f32::MAX, f32::min);
    let last_right = cols.iter().map(|c| c.right).fold(0.0, f32::max);
    let overlap_col = |w: &Word| cols.iter().position(|c| w.bbox.x0 <= c.right + tol && w.bbox.x1 >= c.left - tol);

    // 2. Región.
    // Una línea sin etiqueta cuyos únicos valores son años (cuatro dígitos sin separador,
    // "2026  2025") es cabecera: en una fila de datos, ese número llevaría separador.
    let years_only = |l: &Line| {
        let year = |w: &Word| w.text.len() == 4 && w.text.chars().all(|c| c.is_ascii_digit()) && matches!(&w.text[..2], "19" | "20");
        l.words.iter().all(|w| w.bbox.x1 >= first_col_left - tol) && isolated_nums(l).all(year)
    };
    let has_data = |l: &Line| !years_only(l) && isolated_nums(l).any(|w| in_col(w).is_some());
    let first = lines.iter().position(has_data)?;
    // Línea de cabecera: sin datos, con alguna frase sobre las columnas, y cada frase o en
    // la zona de etiquetas (el rótulo de esa columna, "Concepto") o sobre columnas. Una frase
    // que cruza de las etiquetas a las columnas es un título o texto corrido.
    let over_cols = |b: &BBox| cols.iter().any(|c| b.x0 <= c.right + tol && b.x1 >= c.left - tol);
    let is_header = |l: &Line| {
        let boxes: Vec<BBox> = phrases(&l.words).iter().map(|p| union(p.iter().map(|w| w.bbox))).collect();
        !has_data(l) && boxes.iter().any(|b| b.x1 >= first_col_left && over_cols(b)) && boxes.iter().all(|b| b.x1 < first_col_left || (b.x0 >= first_col_left - 60.0 && over_cols(b)))
    };
    let is_label = |l: &Line| l.words.iter().all(|w| w.bbox.x1 < first_col_left);
    let mut start = first;
    let mut in_header = false;
    while start > 0 {
        let l = &lines[start - 1];
        let gap = lines[start].baseline - l.baseline;
        // Entre la cabecera y el primer dato suele haber aire; entre líneas de cabecera, menos.
        let reach = if in_header { 4.0 } else { 6.0 };
        if is_header(l) && gap < reach * l.size() {
            in_header = true;
        } else if in_header || !is_label(l) || gap > 30.0 {
            break;
        }
        start -= 1;
    }
    // La cabecera son las líneas de columnas que quedaron arriba; las etiquetas sueltas entre
    // la cabecera y el primer dato ya son filas.
    let data_start = (start..first).find(|&i| !is_header(&lines[i])).unwrap_or(first);
    let mut end = first;
    while end + 1 < lines.len() {
        let l = &lines[end + 1];
        // Texto corrido que atraviesa las columnas sin alinearse: fin de tabla.
        let crosses = l.words.iter().any(|w| w.bbox.x1 > first_col_left && in_col(w).is_none() && overlap_col(w).is_none());
        // Una frase que sigue después de la última columna: texto, salvo que sean solo
        // valores o un token corto (una columna que no se detectó, una llamada).
        let tail = phrases(&l.words).last().is_some_and(|p| {
            let b = union(p.iter().map(|w| w.bbox));
            let value = p.iter().all(|w| is_num(w) || is_filler(w)) || (p.len() == 1 && b.width() <= 4.0 * p[0].size);
            b.x1 > last_right + tol && !value
        });
        let prose = tail || (crosses && !has_data(l));
        let far = l.baseline - lines[end].baseline > 4.0 * l.size().max(lines[end].size());
        // Dos líneas de cabecera seguidas: empieza otra tabla.
        let next_header = is_header(l) && lines.get(end + 2).is_some_and(is_header);
        if prose || far || next_header {
            break;
        }
        end += 1;
    }

    let ncols = cols.len() + 1;

    // 5. Cabecera: frases (palabras a menos de 0,6 × tamaño) ubicadas en las columnas que cubren.
    let mut header: Vec<Vec<Option<GridCell>>> = Vec::new();
    let cols = cols.to_vec();
    for l in &lines[start..data_start] {
        let mut row: Vec<Option<GridCell>> = vec![None; ncols];
        for phrase in phrases(&l.words) {
            let b = union(phrase.iter().map(|w| w.bbox));
            let cover = |c: &Column| b.x1.min(c.right) - b.x0.max(c.left);
            let covered: Vec<usize> = (0..cols.len()).filter(|&i| cover(&cols[i]) > 0.3 * (cols[i].right - cols[i].left).max(1.0)).collect();
            let (ci, span) = match (covered.first(), covered.last()) {
                (Some(&a), Some(&z)) => (a + 1, z - a + 1),
                _ if b.x1 < first_col_left => (0, 1),
                _ => {
                    // La columna más cercana por el centro.
                    let centre = (b.x0 + b.x1) / 2.0;
                    let near = (0..cols.len()).min_by(|&i, &j| (cols[i].right - centre).abs().total_cmp(&(cols[j].right - centre).abs())).unwrap();
                    (near + 1, 1)
                }
            };
            put(&mut row, ci, cell(phrase.iter().copied()), span);
        }
        header.push(row);
    }

    // Filas de datos: cada palabra en su columna, o en la etiqueta.
    struct Raw<'a> {
        line: &'a Line,
        label: Vec<&'a Word>,
        cells: Vec<Vec<&'a Word>>,
    }
    let mut raws: Vec<Raw> = Vec::new();
    for l in &lines[data_start..=end] {
        let mut cells: Vec<Vec<&Word>> = vec![Vec::new(); ncols];
        let mut label = Vec::new();
        for w in &l.words {
            // Alineada con una columna, encima de una, o en la zona de columnas sin tocar
            // ninguna: la más cercana. A la izquierda de todas, es etiqueta.
            let nearest = || {
                let d = |c: &Column| (c.left - w.bbox.x1).max(w.bbox.x0 - c.right).max(0.0);
                (0..cols.len()).min_by(|&i, &j| d(&cols[i]).total_cmp(&d(&cols[j])))
            };
            let placed = in_col(w).or_else(|| overlap_col(w).filter(|_| w.bbox.x0 > first_col_left - 20.0)).or_else(|| nearest().filter(|_| w.bbox.x0 > first_col_left));
            match placed {
                Some(ci) => cells[ci + 1].push(w),
                None => label.push(w),
            }
        }
        raws.push(Raw { line: l, label, cells });
    }
    let has_cells = |r: &Raw| r.cells.iter().any(|c| !c.is_empty());

    // 3. Interlineado típico entre filas (mediana) para unir etiquetas partidas.
    let mut gaps: Vec<f32> = raws.windows(2).map(|p| p[1].line.baseline - p[0].line.baseline).collect();
    gaps.sort_by(f32::total_cmp);
    let typical = gaps.get(gaps.len() / 2).copied().unwrap_or(14.0);

    // Niveles de sangría: los x0 de etiqueta agrupados.
    let mut xs: Vec<f32> = raws.iter().filter_map(|r| r.label.first().map(|w| w.bbox.x0)).collect();
    xs.sort_by(f32::total_cmp);
    let mut levels: Vec<f32> = Vec::new();
    for x in xs {
        if levels.last().is_none_or(|&l| x - l > 2.5) {
            levels.push(x);
        }
    }
    let level_of = |x: f32| levels.iter().rposition(|&l| x >= l - 0.5).unwrap_or(0);

    // 4. Trazos horizontales que tocan la tabla, con los segmentos colineales unidos.
    let mut segs: Vec<BBox> = strokes.iter().filter(|r| r.horizontal).map(|r| r.bbox).filter(|b| b.x1 > first_col_left - 40.0 && b.x0 < last_right + 10.0).collect();
    segs.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    let mut hrules: Vec<BBox> = Vec::new();
    for b in segs {
        match hrules.last_mut() {
            Some(r) if (b.y0 - r.y0).abs() < 1.0 && b.x0 - r.x1 < 10.0 => *r = r.union(b),
            _ => hrules.push(b),
        }
    }
    // Rayas a distinta altura entre dos filas; dos tramos a la misma altura son una sola.
    let rules_between = |top: f32, bottom: f32| {
        let mut ys: Vec<f32> = hrules.iter().filter(|b| b.y0 > top && b.y1 < bottom).map(|b| b.y0).collect();
        ys.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        ys.len().min(u8::MAX as usize) as u8
    };

    let mut rows: Vec<GridRow> = Vec::new();
    // Arranca justo arriba de la primera fila: la raya bajo la cabecera no es de ninguna fila.
    let mut prev_centre = raws[0].line.bbox().y0 - 2.0;
    let mut k = 0;
    while k < raws.len() {
        let mut label: Vec<&Word> = raws[k].label.clone();
        let mut cells = raws[k].cells.clone();
        let mut last = k;
        let tight = |a: usize, b: usize| raws[b].line.baseline - raws[a].line.baseline < 0.8 * typical;
        let bold_of = |ws: &[&Word]| ws.iter().all(|w| w.bold);
        // Etiqueta sin celdas que sigue en la línea de abajo.
        while cells.iter().all(Vec::is_empty) && last + 1 < raws.len() && tight(last, last + 1) {
            let n = &raws[last + 1];
            // Mismo x, o con el mismo peso a cualquier x (sangría francesa, en los dos
            // sentidos): una etiqueta en negrita sin celdas seguida de filas normales es un
            // título de sección, no una etiqueta partida.
            let continues = match (label.first(), n.label.first()) {
                (Some(a), Some(b)) => (a.bbox.x0 - b.bbox.x0).abs() < 1.5 || bold_of(&label) == bold_of(&n.label),
                _ => false,
            };
            if !continues {
                break;
            }
            label.extend(n.label.iter());
            cells = n.cells.clone();
            last += 1;
        }
        // Continuación de la etiqueta de una fila que ya tenía celdas, salvo que la línea
        // sea el comienzo de la fila siguiente (etiqueta partida con los números abajo, que
        // es lo más común).
        while has_cells(&raws[k]) && last + 1 < raws.len() && tight(last, last + 1) {
            let n = &raws[last + 1];
            let mut j = last + 2;
            while j < raws.len() && !has_cells(&raws[j]) && tight(j - 1, j) {
                j += 1;
            }
            let starts_next = j < raws.len() && has_cells(&raws[j]) && tight(j - 1, j);
            let continues = !has_cells(n)
                && !starts_next
                && match (label.first(), n.label.first()) {
                    (Some(a), Some(b)) => b.bbox.x0 >= a.bbox.x0 - 1.5 && bold_of(&label) == bold_of(&n.label),
                    _ => false,
                };
            if !continues {
                break;
            }
            label.extend(n.label.iter());
            last += 1;
        }
        let mut out: Vec<Option<GridCell>> = cells.iter().map(|ws| (!ws.is_empty()).then(|| cell(ws.iter().copied()))).collect();
        if !label.is_empty() {
            out[0] = Some(cell(label.iter().copied()));
        }
        rows.push(GridRow {
            cells: out,
            format: RowFormat {
                bold: !label.is_empty() && label.iter().all(|w| w.bold),
                indent: label.first().map_or(0, |w| level_of(w.bbox.x0)).min(u8::MAX as usize) as u8,
                rules_above: rules_between(prev_centre, raws[k].line.centre()),
            },
        });
        prev_centre = raws[last].line.centre();
        k = last + 1;
    }

    let rules_below = rules_between(prev_centre, prev_centre + typical);
    let bbox = union(lines[start..=end].iter().map(Line::bbox));
    let mut table = Grid { columns: cols, header, rows, rules_below, bbox };
    prune_empty_columns(&mut table);
    Some((start..end + 1, table))
}

/// Palabras consecutivas a menos de 0,6 × tamaño forman una frase de cabecera.
fn phrases(words: &[Word]) -> Vec<Vec<&Word>> {
    let mut out: Vec<Vec<&Word>> = Vec::new();
    for w in words {
        match out.last_mut() {
            Some(p) if w.bbox.x0 - p.last().unwrap().bbox.x1 < 0.6 * w.size => p.push(w),
            _ => out.push(vec![w]),
        }
    }
    out
}

fn put(row: &mut [Option<GridCell>], ci: usize, c: GridCell, span: usize) {
    match &mut row[ci] {
        Some(prev) => {
            prev.words.extend(c.words);
            prev.span = prev.span.max(span as u16);
        }
        slot => *slot = Some(GridCell { span: span as u16, ..c }),
    }
}

/// Quita las columnas (salvo la de etiquetas) donde no quedó ninguna celda; una celda de
/// cabecera que abarcaba columnas quitadas se achica.
pub(crate) fn prune_empty_columns(t: &mut Grid) {
    let n = t.ncols();
    let used: Vec<bool> = (0..n).map(|c| c == 0 || t.rows.iter().any(|r| r.cells[c].is_some())).collect();
    if used.iter().all(|&u| u) {
        return;
    }
    let shrink = |cells: &mut Vec<Option<GridCell>>| {
        for (c, slot) in cells.iter_mut().enumerate() {
            if let Some(cell) = slot {
                let end = (c + cell.span as usize).min(n);
                cell.span = (c..end).filter(|&i| used[i]).count().max(1) as u16;
            }
        }
        // Una celda de cabecera sobre una columna quitada pasa a la siguiente que sí queda.
        for c in 0..n {
            if !used[c]
                && cells[c].is_some()
                && let Some(to) = (c + 1..n).find(|&i| used[i])
            {
                let moved = cells[c].take().unwrap();
                put(cells, to, moved, 1);
            }
        }
        let mut i = 0;
        cells.retain(|_| {
            i += 1;
            used[i - 1]
        });
    };
    for h in &mut t.header {
        shrink(h);
    }
    for r in &mut t.rows {
        shrink(&mut r.cells);
    }
    let mut k = 0;
    t.columns.retain(|_| {
        k += 1;
        used[k]
    });
}

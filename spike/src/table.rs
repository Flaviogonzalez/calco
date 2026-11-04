// Layout de página, segundo escalón: líneas → tabla con grilla, sin saber qué significa.
//
// Reglas (todas geométricas):
//   1. Columnas: bordes derechos de tokens numéricos que se repiten (ver abajo).
//   2. Región: desde la primera línea con un número en una columna, hacia arriba por
//      etiquetas sueltas y después por la cabecera (palabras dentro de columnas), y hacia
//      abajo mientras las líneas no crucen las columnas con texto corrido.
//   3. Etiquetas partidas: una fila sin celdas se une con la siguiente si arranca en el
//      mismo x y el salto vertical es menor que el interlineado típico de la tabla.
//   4. rule_above: un trazo horizontal entre el centro de la fila anterior y el de esta.
//      Los segmentos colineales (Word parte cada borde por celda) cuentan como un trazo.

use crate::ir::{BBox, PageIr};
use crate::lines::{Line, Word};
use serde::Serialize;

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum Cell {
    Text(String),
    Num { num: i64 },
    Date { date: String },
}

#[derive(Serialize, Debug)]
pub struct Row {
    pub cells: Vec<Option<Cell>>,
    pub style: Style,
}

#[derive(Serialize, Debug, Default)]
pub struct Style {
    pub bold: bool,
    pub indent: usize,
    pub rule_above: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub double_rule_above: bool,
}

#[derive(Serialize, Debug)]
pub struct Table {
    pub header: Vec<Vec<Option<Cell>>>,
    pub rows: Vec<Row>,
    /// Cantidad de trazos debajo de la última fila.
    pub rule_below_last: usize,
    pub bbox: BBox,
}

#[derive(Debug, Clone, Copy)]
struct Column {
    right: f32,
    left: f32,
}

pub fn parse_token(s: &str) -> Cell {
    let neg = s.starts_with('(') && s.ends_with(')');
    let core = s.trim_start_matches('(').trim_end_matches(')');
    let is_num = !core.is_empty()
        && core.split('.').enumerate().all(|(i, g)| g.chars().all(|c| c.is_ascii_digit()) && if i == 0 { (1..=3).contains(&g.len()) } else { g.len() == 3 });
    if is_num {
        let v: i64 = core.replace('.', "").parse().unwrap();
        return Cell::Num { num: if neg { -v } else { v } };
    }
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() == 3 && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) && parts[2].len() == 4 {
        return Cell::Date { date: format!("{}-{:0>2}-{:0>2}", parts[2], parts[1], parts[0]) };
    }
    Cell::Text(s.to_string())
}

fn is_num(w: &Word) -> bool {
    matches!(parse_token(&w.text), Cell::Num { .. })
}

pub fn detect(ir: &PageIr, lines: &[Line]) -> Option<Table> {
    // 1. Columnas por borde derecho de números.
    let cluster = |rights: &mut Vec<f32>| {
        rights.sort_by(f32::total_cmp);
        let mut out: Vec<(f32, usize)> = Vec::new();
        let mut i = 0;
        while i < rights.len() {
            let j = rights[i..].iter().position(|&r| r - rights[i] > 2.0).map_or(rights.len(), |p| i + p);
            out.push((rights[i..j].iter().sum::<f32>() / (j - i) as f32, j - i));
            i = j;
        }
        out
    };
    let mut rights: Vec<f32> = lines.iter().flat_map(|l| l.words.iter().filter(|w| is_num(w)).map(|w| w.bbox.x1)).collect();
    // Fuertes: ≥3 apariciones.
    let strong: Vec<f32> = cluster(&mut rights).into_iter().filter(|c| c.1 >= 3).map(|c| c.0).collect();
    if strong.is_empty() {
        return None;
    }
    let on_strong = |w: &Word| strong.iter().any(|&r| (w.bbox.x1 - r).abs() <= 2.0);
    // Débiles: 2 apariciones, contando solo líneas que también tienen un número en una
    // columna fuerte (la columna de notas). Un "182" en el bloque de firmas no abre columna.
    let mut weak_rights: Vec<f32> = lines.iter()
        .filter(|l| l.words.iter().any(|w| is_num(w) && on_strong(w)))
        .flat_map(|l| l.words.iter().filter(|w| is_num(w) && !on_strong(w)).map(|w| w.bbox.x1))
        .collect();
    let weak: Vec<f32> = cluster(&mut weak_rights).into_iter().filter(|c| c.1 >= 2).map(|c| c.0).collect();
    let mut cols: Vec<Column> = strong.iter().chain(weak.iter()).map(|&right| Column { right, left: right }).collect();
    cols.sort_by(|a, b| a.right.total_cmp(&b.right));
    // Ancho de cada columna: el número más ancho que cae en ella.
    for l in lines {
        for w in l.words.iter().filter(|w| is_num(w)) {
            if let Some(c) = cols.iter_mut().find(|c| (w.bbox.x1 - c.right).abs() <= 2.0) {
                c.left = c.left.min(w.bbox.x0);
            }
        }
    }
    let in_col = |w: &Word| cols.iter().position(|c| (w.bbox.x1 - c.right).abs() <= 2.0);
    let first_col_left = cols.iter().map(|c| c.left).fold(f32::MAX, f32::min);
    let last_right = cols.iter().map(|c| c.right).fold(0.0, f32::max);
    // Una palabra de cabecera pertenece a la columna con la que se superpone.
    let overlap_col = |w: &Word| cols.iter().position(|c| w.bbox.x0 <= c.right + 2.0 && w.bbox.x1 >= c.left - 2.0);

    // 2. Región.
    let has_data = |l: &Line| l.words.iter().any(|w| is_num(w) && in_col(w).is_some());
    let first = lines.iter().position(has_data)?;
    let is_header = |l: &Line| l.words.iter().all(|w| w.bbox.x0 >= first_col_left - 60.0 && overlap_col(w).is_some());
    let is_label = |l: &Line| l.words.iter().all(|w| w.bbox.x1 < first_col_left);
    let mut start = first;
    let mut in_header = false;
    while start > 0 {
        let l = &lines[start - 1];
        let gap = lines[start].baseline - l.baseline;
        if is_header(l) {
            in_header = true;
        } else if in_header || !is_label(l) || gap > 30.0 {
            break;
        }
        start -= 1;
    }
    // La cabecera son las líneas de columnas que quedaron arriba; las etiquetas sueltas
    // entre la cabecera y el primer dato ya son filas.
    let data_start = (start..first).find(|&i| !is_header(&lines[i])).unwrap_or(first);
    let mut end = first;
    while end + 1 < lines.len() {
        let l = &lines[end + 1];
        // Texto corrido que atraviesa las columnas sin alinearse: fin de tabla.
        let crosses = l.words.iter().any(|w| w.bbox.x1 > first_col_left && in_col(w).is_none() && overlap_col(w).is_none());
        let prose = l.words.last().is_some_and(|w| w.bbox.x1 > last_right + 2.0) || (crosses && !has_data(l));
        if prose {
            break;
        }
        end += 1;
    }

    // Cabecera: líneas antes de la primera fila de datos, cada palabra en su columna.
    // La columna 0 es la de etiquetas.
    let ncols = cols.len() + 1;
    let mut header = Vec::new();
    for l in &lines[start..data_start] {
        let mut row: Vec<Option<Cell>> = vec![None; ncols];
        for w in &l.words {
            let ci = overlap_col(w).unwrap() + 1;
            row[ci] = Some(parse_token(&w.text));
        }
        header.push(row);
    }

    // Filas de datos.
    struct Raw<'a> {
        line: &'a Line,
        label: Vec<&'a Word>,
        cells: Vec<Option<Cell>>,
    }
    let mut raws: Vec<Raw> = Vec::new();
    for l in &lines[data_start..=end] {
        let mut cells = vec![None; ncols];
        let mut label = Vec::new();
        for w in &l.words {
            match in_col(w).or_else(|| overlap_col(w).filter(|_| w.bbox.x0 > first_col_left - 20.0)) {
                Some(ci) => cells[ci + 1] = Some(parse_token(&w.text)),
                None => label.push(w),
            }
        }
        raws.push(Raw { line: l, label, cells });
    }

    // 3. Interlineado típico entre filas (mediana) para unir etiquetas partidas.
    let mut gaps: Vec<f32> = raws.windows(2).map(|p| p[1].line.baseline - p[0].line.baseline).collect();
    gaps.sort_by(f32::total_cmp);
    let typical = gaps.get(gaps.len() / 2).copied().unwrap_or(14.0);

    // Niveles de sangría: agrupar los x0 de etiqueta.
    let mut xs: Vec<f32> = raws.iter().filter_map(|r| r.label.first().map(|w| w.bbox.x0)).collect();
    xs.sort_by(f32::total_cmp);
    let mut levels: Vec<f32> = Vec::new();
    for x in xs {
        if levels.last().is_none_or(|&l| x - l > 2.5) {
            levels.push(x);
        }
    }
    let level_of = |x: f32| levels.iter().rposition(|&l| x >= l - 0.5).unwrap_or(0);

    // Trazos horizontales que tocan la tabla, con los segmentos colineales unidos.
    let mut segs: Vec<BBox> = ir.rules.iter().filter(|r| r.horizontal).map(|r| r.bbox)
        .filter(|b| b.x1 > first_col_left - 40.0 && b.x0 < last_right + 10.0).collect();
    segs.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    let mut hrules: Vec<BBox> = Vec::new();
    for b in segs {
        match hrules.last_mut() {
            Some(r) if (b.y0 - r.y0).abs() < 1.0 && b.x0 - r.x1 < 10.0 => *r = crate::lines::union(*r, b),
            _ => hrules.push(b),
        }
    }
    let rules_between = |top: f32, bottom: f32| hrules.iter().filter(|b| b.y0 > top && b.y1 < bottom).collect::<Vec<_>>();
    // Doble raya: dos trazos a menos de 4pt; si están más lejos son separadores distintos.
    let is_double = |rs: &[&BBox]| rs.windows(2).any(|p| p[1].y0 - p[0].y1 < 4.0);
    let centre = |l: &Line| {
        let (t, b) = l.words.iter().fold((f32::MAX, 0.0f32), |(t, b), w| (t.min(w.bbox.y0), b.max(w.bbox.y1)));
        (t + b) / 2.0
    };

    let mut rows: Vec<Row> = Vec::new();
    // Arranca justo arriba de la primera fila: el trazo bajo la cabecera no cuenta como suyo.
    let mut prev_centre = raws[0].line.words.iter().map(|w| w.bbox.y0).fold(f32::MAX, f32::min) - 2.0;
    let mut k = 0;
    while k < raws.len() {
        let r = &raws[k];
        let mut label_words: Vec<&Word> = r.label.clone();
        let mut cells = r.cells.clone();
        let mut last = k;
        // Etiqueta sin celdas que sigue en la línea de abajo, mismo x, interlineado apretado.
        while cells.iter().all(Option::is_none) && last + 1 < raws.len() {
            let n = &raws[last + 1];
            let same_x = match (label_words.first(), n.label.first()) {
                (Some(a), Some(b)) => (a.bbox.x0 - b.bbox.x0).abs() < 1.5,
                _ => false,
            };
            if same_x && n.line.baseline - raws[last].line.baseline < 0.8 * typical {
                label_words.extend(n.label.iter());
                cells = n.cells.clone();
                last += 1;
            } else {
                break;
            }
        }
        let n_rules = rules_between(prev_centre, centre(r.line));
        let text = label_words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            cells[0] = Some(Cell::Text(text));
        }
        let all_words: Vec<&Word> = (k..=last).flat_map(|i| raws[i].line.words.iter()).collect();
        rows.push(Row {
            cells,
            style: Style {
                bold: label_words.iter().all(|w| w.bold) && !label_words.is_empty(),
                indent: label_words.first().map_or(0, |w| level_of(w.bbox.x0)),
                rule_above: !n_rules.is_empty(),
                double_rule_above: is_double(&n_rules),
            },
        });
        prev_centre = centre(raws[last].line);
        let _ = all_words;
        k = last + 1;
    }

    // Trazo debajo de la última fila (la doble raya del total final suele estar acá).
    let rule_below_last = rules_between(prev_centre, prev_centre + typical).len();
    let region: Vec<&Word> = lines[start..=end].iter().flat_map(|l| l.words.iter()).collect();
    let bbox = region.iter().skip(1).fold(region[0].bbox, |b, w| crate::lines::union(b, w.bbox));
    Some(Table { header, rows, rule_below_last, bbox })
}

//! Hoja → regiones, antes de leerla. Una región es una zona que se lee por su lado: su texto
//! no se mezcla con el de las otras y su lugar en el orden de lectura sale del árbol de
//! cortes, no de la altura.
//!
//! Solo corta donde la hoja no deja dudas, con evidencia de cómo se dibuja un PDF:
//!   1. Marcos: trazos conectados que cierran un rectángulo (el borde de una tabla de Word,
//!      un recuadro). Lo que cae adentro es del marco. Un marco que encierra todo el texto
//!      de la hoja es un borde de página y no separa nada; uno que sigue las columnas o los
//!      renglones del texto pegado a él (una fila de total o una columna en un recuadro) es
//!      un resaltado.
//!      Marcos pegados que comparten un borde son la misma grilla.
//!   2. Canales verticales: una franja en blanco entre dos flujos de texto (cuatro renglones
//!      o más, con interlineado regular) cuyos renglones no coinciden: bloques
//!      independientes, cada uno con su interlineado. Si los renglones
//!      de los dos lados están a la misma altura, puede ser una tabla o un formulario de
//!      etiqueta y valor: eso no lo decide la segmentación sino las estrategias de cada
//!      región. Una raya horizontal que cruza el canal también une a los dos lados.
//!   3. Franjas horizontales: solo para encontrar canales que no atraviesan la hoja entera.
//!      Las franjas vecinas que no se cortaron se vuelven a unir, así que una hoja de una
//!      sola columna es una sola región y se lee como antes.

use crate::words::{Line, Word, union};
use ir::{BBox, Stroke};
use serde::Serialize;
use std::cell::RefCell;

/// Dos trazos se tocan si sus cajas, agrandadas esto, se superponen: Word parte cada borde
/// por celda y una doble raya son dos trazos a un punto y medio.
const TOUCH: f32 = 2.0;
/// Blanco máximo entre dos marcos apilados de la misma grilla, en tamaños de letra.
const STACK_GAP: f32 = 1.5;
/// Distancia máxima, en tamaños de letra, del texto al costado de un marco que sigue sus
/// renglones.
const BESIDE: f32 = 4.5;
/// Fracción de cada lado de la caja que tienen que cubrir los trazos para que sea un marco.
const EDGE_COVER: f32 = 0.9;
/// Una figura escalonada: cada lado cubierto al menos en esta fracción, y en promedio en esta.
const STEP_SIDE: f32 = 0.4;
const STEP_MEAN: f32 = 0.75;
/// Distancia de un trazo al lado de la caja para contar como ese lado.
const EDGE_TOL: f32 = 3.0;
/// Un hueco de más de 2,5 × tamaño dentro de un renglón lo parte en tramos (como en
/// `blocks`): las unidades que se reparten entre regiones.
const SEGMENT_GAP: f32 = 2.5;
/// Ancho mínimo de un canal vertical, en tamaños de letra.
const GUTTER: f32 = 1.0;
/// Alto mínimo del blanco entre dos franjas, en tamaños de letra.
const BAND_GAP: f32 = 0.8;
/// Dos renglones a menos de esto (× tamaño) están a la misma altura.
const SAME_ROW: f32 = 0.3;
/// Fracción de renglones alineados con el otro lado a partir de la cual dos zonas van juntas.
const ALIGNED: f32 = 0.5;
/// Un flujo de texto: renglones mínimos, y cuántos saltos (fracción) tienen que estar a
/// `FLOW_STEP` del típico.
const FLOW_ROWS: usize = 4;
const FLOW_STEP: f32 = 0.15;
const FLOW_REGULAR: f32 = 0.75;

/// Una región, en orden de lectura.
#[derive(Debug, Clone)]
pub struct Region {
    /// La parte de la hoja que le toca: las regiones de una hoja la cubren sin superponerse.
    pub cell: BBox,
    /// El texto que no está en ningún marco.
    pub lines: Vec<Line>,
    /// Los marcos de la región, de arriba hacia abajo.
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub bbox: BBox,
    pub lines: Vec<Line>,
}

/// Una palabra de `lines`: (renglón, palabra).
type WordRef = (usize, usize);

/// Lo que se reparte al cortar: un tramo de renglón o un marco entero.
#[derive(Debug, Clone)]
enum Atom {
    Segment { line: usize, words: Vec<usize>, bbox: BBox, baseline: f32, size: f32 },
    Frame(usize),
}

/// Lo que decidió la segmentación de una hoja: cada marco candidato y cada canal vertical que
/// evaluó, con el motivo.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Trace {
    pub frames: Vec<FrameTrace>,
    pub gutters: Vec<GutterTrace>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FrameTrace {
    pub bbox: BBox,
    pub verdict: FrameVerdict,
}

/// Qué pasó con un marco candidato.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrameVerdict {
    /// Es una región.
    Region,
    /// No encierra texto.
    Empty,
    /// Encierra todo el texto de la hoja: un borde de página.
    WholeText,
    /// Sigue las columnas del texto de arriba o de abajo (`edges` bordes en común).
    ContinuesColumns { edges: usize },
    /// Sigue los renglones del texto del costado.
    ContinuesRows { rows: usize, of: usize },
}

#[derive(Debug, Clone, Serialize)]
pub struct GutterTrace {
    /// El canal: de `x0` a `x1`, en la franja de `y0` a `y1`.
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
    pub verdict: GutterVerdict,
}

/// Qué pasó con un canal vertical candidato.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GutterVerdict {
    /// Corta: los dos lados se leen por separado.
    Cut,
    /// Una raya lo cruza.
    RuleAcross,
    /// Algún lado no es un flujo de texto (renglones de cada lado).
    NotFlow { left: usize, right: usize },
    /// Los renglones coinciden en altura de los dos lados.
    Aligned { aligned: usize, of: usize },
}

struct Page {
    trace: RefCell<Trace>,
    frames: Vec<BBox>,
    /// Rayas horizontales que no son parte de un marco.
    rules: Vec<BBox>,
}

impl Page {
    fn bbox(&self, a: &Atom) -> BBox {
        match a {
            Atom::Segment { bbox, .. } => *bbox,
            Atom::Frame(i) => self.frames[*i],
        }
    }
}

/// Las regiones de una hoja, en orden de lectura. `page` es la caja que reparten.
pub fn segment(lines: &[Line], strokes: &[Stroke], page: BBox) -> Vec<Region> {
    segment_traced(lines, strokes, page).0
}

/// Como [`segment`], con lo que decidió y por qué.
pub fn segment_traced(lines: &[Line], strokes: &[Stroke], page: BBox) -> (Vec<Region>, Trace) {
    segment_with(lines, strokes, page, Options::default())
}

/// Variantes de la segmentación, para las estrategias que leen cada grilla dibujada como tabla.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Un marco que sigue la estructura del texto pegado a él también es una región (el
    /// veredicto queda en el registro igual): una tabla partida en recuadros sigue las columnas
    /// de sus vecinos, igual que una fila de total resaltada.
    pub keep_highlights: bool,
    /// También es marco una figura escalonada de recuadros que se tocan (una cabecera más
    /// angosta pegada sobre el cuerpo): cada lado de la caja cubierto en parte y, en promedio,
    /// la mayor parte.
    pub stepped_frames: bool,
}

/// Como [`segment_traced`], con las variantes de `options`.
pub fn segment_with(lines: &[Line], strokes: &[Stroke], page: BBox, options: Options) -> (Vec<Region>, Trace) {
    let keep_highlights = options.keep_highlights;
    let mut trace = Trace::default();
    let all: Vec<WordRef> = lines.iter().enumerate().flat_map(|(li, l)| (0..l.words.len()).map(move |wi| (li, wi))).collect();
    let word = |r: &WordRef| &lines[r.0].words[r.1];
    let inside = |b: &BBox, w: &Word| {
        let (cx, cy) = ((w.bbox.x0 + w.bbox.x1) / 2.0, (w.bbox.y0 + w.bbox.y1) / 2.0);
        b.x0 <= cx && cx <= b.x1 && b.y0 <= cy && cy <= b.y1
    };

    // 1. Marcos con texto, sin el de la hoja entera.
    let size = median(all.iter().map(|r| word(r).size)).unwrap_or(10.0);
    let (boxes, framed) = frames(strokes, size, options.stepped_frames);
    let boxes: Vec<BBox> = boxes
        .into_iter()
        .filter(|b| {
            let n = all.iter().filter(|r| inside(b, word(r))).count();
            let verdict = if n == 0 { FrameVerdict::Empty } else if n == all.len() { FrameVerdict::WholeText } else { return true };
            trace.frames.push(FrameTrace { bbox: *b, verdict });
            false
        })
        .collect();
    // Un marco que sigue la estructura del texto pegado a él resalta un pedazo de ella: una
    // fila de total en un recuadro (sus tramos siguen las columnas de arriba o de abajo) o
    // una columna en un recuadro (sus tramos siguen los renglones del costado). No es una
    // región. Se comparan tramos y no palabras: en un párrafo justificado siempre hay alguna
    // palabra que coincide por casualidad.
    let reach = STACK_GAP * size;
    let spans: Vec<BBox> = lines.iter().flat_map(|l| segments(l).into_iter().map(|ws| union(ws.iter().map(|&wi| l.words[wi].bbox)))).collect();
    let centre_in = |b: &BBox, s: &BBox| {
        let (cx, cy) = ((s.x0 + s.x1) / 2.0, (s.y0 + s.y1) / 2.0);
        b.x0 <= cx && cx <= b.x1 && b.y0 <= cy && cy <= b.y1
    };
    let continues = |b: &BBox| {
        let free: Vec<&BBox> = spans.iter().filter(|s| !boxes.iter().any(|o| centre_in(o, s))).collect();
        let inner: Vec<&BBox> = spans.iter().filter(|s| centre_in(b, s)).collect();
        let edge = |a: f32, z: f32| (a - z).abs() <= EDGE_TOL;
        let above_below: Vec<&&BBox> = free.iter().filter(|s| s.y1 >= b.y0 - reach && s.y0 <= b.y1 + reach).collect();
        // Bordes de columna distintos que coinciden: el margen izquierdo, que comparten las
        // etiquetas con cualquier párrafo, cuenta una sola vez.
        let mut shared: Vec<f32> = inner
            .iter()
            .flat_map(|s| {
                let left = above_below.iter().any(|o| edge(o.x0, s.x0)).then_some(-s.x0);
                let right = above_below.iter().any(|o| edge(o.x1, s.x1)).then_some(s.x1);
                [left, right]
            })
            .flatten()
            .collect();
        shared.sort_by(f32::total_cmp);
        shared.dedup_by(|a, b| (*a - *b).abs() <= EDGE_TOL);
        let columns = shared.len();
        let beside: Vec<&&BBox> = free.iter().filter(|s| s.y0 < b.y1 && s.y1 > b.y0 && (s.x0 - b.x1).max(b.x0 - s.x1) <= BESIDE * size).collect();
        let rows = inner.iter().filter(|s| beside.iter().any(|o| (o.y1 - s.y1).abs() <= SAME_ROW * size)).count();
        if columns >= 2 {
            FrameVerdict::ContinuesColumns { edges: columns }
        } else if rows >= 2 && 2 * rows >= inner.len() {
            FrameVerdict::ContinuesRows { rows, of: inner.len() }
        } else {
            FrameVerdict::Region
        }
    };
    let verdicts: Vec<FrameVerdict> = boxes.iter().map(continues).collect();
    trace.frames.extend(boxes.iter().zip(&verdicts).map(|(b, v)| FrameTrace { bbox: *b, verdict: v.clone() }));
    let boxes: Vec<BBox> = boxes.iter().zip(&verdicts).filter(|(_, v)| keep_highlights || **v == FrameVerdict::Region).map(|(b, _)| *b).collect();
    let rules: Vec<BBox> = strokes.iter().zip(&framed).filter(|(s, f)| s.horizontal && !**f).map(|(s, _)| s.bbox).collect();
    let p = Page { trace: RefCell::new(trace), frames: boxes, rules };
    let frame_of = |r: &WordRef| p.frames.iter().position(|b| inside(b, word(r)));

    // Átomos: los marcos y los tramos del texto suelto.
    let mut atoms: Vec<Atom> = (0..p.frames.len()).map(Atom::Frame).collect();
    for (li, l) in lines.iter().enumerate() {
        let mut seg: Vec<usize> = Vec::new();
        let mut flush = |seg: &mut Vec<usize>| {
            if !seg.is_empty() {
                let ws: Vec<&Word> = seg.iter().map(|&wi| &l.words[wi]).collect();
                let bbox = union(ws.iter().map(|w| w.bbox));
                let size = ws.iter().map(|w| w.size).fold(0.0, f32::max);
                atoms.push(Atom::Segment { line: li, words: std::mem::take(seg), bbox, baseline: l.baseline, size });
            }
        };
        for (wi, w) in l.words.iter().enumerate() {
            if frame_of(&(li, wi)).is_some() {
                flush(&mut seg);
                continue;
            }
            if let Some(&prev) = seg.last()
                && w.bbox.x0 - l.words[prev].bbox.x1 > SEGMENT_GAP * w.size
            {
                flush(&mut seg);
            }
            seg.push(wi);
        }
        flush(&mut seg);
    }

    let mut out = Vec::new();
    cut(&p, atoms, page, &mut out);

    // Cada región con sus renglones y sus marcos.
    let regions = out
        .into_iter()
        .map(|(cell, atoms)| {
            let mut refs: Vec<WordRef> = Vec::new();
            let mut frames: Vec<Frame> = Vec::new();
            for a in &atoms {
                match a {
                    Atom::Segment { line, words, .. } => refs.extend(words.iter().map(|&wi| (*line, wi))),
                    Atom::Frame(i) => {
                        let b = p.frames[*i];
                        let inner: Vec<WordRef> = all.iter().copied().filter(|r| frame_of(r) == Some(*i)).collect();
                        frames.push(Frame { bbox: b, lines: rebuild(lines, inner) });
                    }
                }
            }
            frames.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
            Region { cell, lines: rebuild(lines, refs), frames }
        })
        .collect();
    let mut trace = p.trace.into_inner();
    trace.frames.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
    (regions, trace)
}

/// Los tramos de un renglón (índices de sus palabras): se parte donde hay un hueco de más de
/// `SEGMENT_GAP` × tamaño.
fn segments(l: &Line) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (wi, w) in l.words.iter().enumerate() {
        match out.last_mut() {
            Some(seg) if w.bbox.x0 - l.words[*seg.last().unwrap()].bbox.x1 <= SEGMENT_GAP * w.size => seg.push(wi),
            _ => out.push(vec![wi]),
        }
    }
    out
}

/// Los renglones de un subconjunto de palabras, en el orden de la hoja.
fn rebuild(lines: &[Line], mut refs: Vec<WordRef>) -> Vec<Line> {
    refs.sort();
    let mut out: Vec<Line> = Vec::new();
    let mut current: Option<usize> = None;
    for (li, wi) in refs {
        let w = lines[li].words[wi].clone();
        if current == Some(li) {
            out.last_mut().unwrap().words.push(w);
        } else {
            out.push(Line { baseline: 0.0, words: vec![w] });
            current = Some(li);
        }
    }
    for l in &mut out {
        l.baseline = l.words.iter().map(|w| w.bbox.y1).fold(f32::MIN, f32::max);
    }
    out
}

/// Corta `atoms` (que ocupan `cell`) y agrega las hojas del árbol a `out`, en orden.
fn cut(p: &Page, atoms: Vec<Atom>, cell: BBox, out: &mut Vec<(BBox, Vec<Atom>)>) {
    if atoms.is_empty() {
        return;
    }
    let size = median(atoms.iter().filter_map(|a| match a {
        Atom::Segment { size, .. } => Some(*size),
        Atom::Frame(_) => None,
    }))
    .unwrap_or(10.0);

    // 3. Franjas primero, para que un título que cruza la hoja no tape los canales de abajo;
    // cada una por su lado, y las que no se cortaron se vuelven a unir.
    let bands = bands(p, atoms, size);
    if bands.len() == 1 {
        let (_, atoms) = bands.into_iter().next().unwrap();
        // 2. Un canal vertical entre zonas independientes: izquierda y después derecha.
        match gutter(p, &atoms, size) {
            Some(x) => {
                let (left, right): (Vec<Atom>, Vec<Atom>) = atoms.into_iter().partition(|a| p.bbox(a).x1 <= x);
                cut(p, left, BBox { x1: x, ..cell }, out);
                cut(p, right, BBox { x0: x, ..cell }, out);
            }
            None => out.push((cell, atoms)),
        }
        return;
    }
    let n = bands.len();
    let mut y0 = cell.y0;
    for (k, (mid, atoms)) in bands.into_iter().enumerate() {
        let y1 = if k + 1 == n { cell.y1 } else { mid };
        let band = BBox { y0, y1, ..cell };
        let before = out.len();
        cut(p, atoms, band, out);
        // Una franja que quedó entera se une con la anterior si esa también quedó entera.
        let whole = out.len() == before + 1;
        if whole && before > 0 && k > 0 && joinable(out, before) {
            let (c, a) = out.pop().unwrap();
            let last = out.last_mut().unwrap();
            last.0 = last.0.union(c);
            last.1.extend(a);
        }
        y0 = y1;
    }
}

/// La región anterior a `at` es una franja entera del mismo ancho (no una mitad de un corte
/// vertical), así que la que sigue puede sumarse a ella.
fn joinable(out: &[(BBox, Vec<Atom>)], at: usize) -> bool {
    let (a, b) = (&out[at - 1].0, &out[at].0);
    (a.x0 - b.x0).abs() < 0.01 && (a.x1 - b.x1).abs() < 0.01 && (a.y1 - b.y0).abs() < 0.01
}

/// Las franjas de `atoms`, partidas donde hay un blanco de al menos `BAND_GAP` × tamaño, con
/// la altura del medio de cada blanco.
fn bands(p: &Page, mut atoms: Vec<Atom>, size: f32) -> Vec<(f32, Vec<Atom>)> {
    atoms.sort_by(|a, b| p.bbox(a).y0.total_cmp(&p.bbox(b).y0));
    let mut out: Vec<(f32, f32, Vec<Atom>)> = Vec::new();
    for a in atoms {
        let b = p.bbox(&a);
        match out.last_mut() {
            Some((_, bottom, band)) if b.y0 - *bottom < BAND_GAP * size => {
                *bottom = bottom.max(b.y1);
                band.push(a);
            }
            _ => out.push((b.y0, b.y1, vec![a])),
        }
    }
    let tops: Vec<f32> = out.iter().map(|(top, _, _)| *top).collect();
    out.into_iter().enumerate().map(|(k, (_, bottom, band))| (tops.get(k + 1).map_or(bottom, |t| (bottom + t) / 2.0), band)).collect()
}

/// El canal vertical más ancho que separa zonas independientes, si hay alguno.
fn gutter(p: &Page, atoms: &[Atom], size: f32) -> Option<f32> {
    let mut spans: Vec<(f32, f32)> = atoms.iter().map(|a| (p.bbox(a).x0, p.bbox(a).x1)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (x0, x1) in spans {
        match merged.last_mut() {
            Some(m) if x0 <= m.1 => m.1 = m.1.max(x1),
            _ => merged.push((x0, x1)),
        }
    }
    let mut gaps: Vec<(f32, f32)> = merged.windows(2).map(|w| (w[0].1, w[1].0)).filter(|(a, b)| b - a >= (GUTTER * size).max(6.0)).collect();
    gaps.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    let extent = union(atoms.iter().map(|a| p.bbox(a)));
    gaps.into_iter()
        .find(|&(a, b)| {
            let verdict = independent(p, atoms, a, b);
            let cut = verdict == GutterVerdict::Cut;
            p.trace.borrow_mut().gutters.push(GutterTrace { x0: a, x1: b, y0: extent.y0, y1: extent.y1, verdict });
            cut
        })
        .map(|(a, b)| (a + b) / 2.0)
}

/// ¿Los dos lados del canal `a..b` se leen por separado? No, si una raya lo cruza a la
/// altura de los dos, o si la mitad o más de los renglones del lado más chico tienen un
/// renglón a la misma altura del otro lado.
fn independent(p: &Page, atoms: &[Atom], a: f32, b: f32) -> GutterVerdict {
    let (left, right): (Vec<&Atom>, Vec<&Atom>) = atoms.iter().partition(|x| p.bbox(x).x1 <= a);
    let span = |side: &[&Atom]| union(side.iter().map(|x| p.bbox(x)));
    let (l, r) = (span(&left), span(&right));
    let (top, bottom) = (l.y0.max(r.y0), l.y1.min(r.y1));
    if p.rules.iter().any(|s| s.x0 < a && s.x1 > b && s.y0 >= top - 1.0 && s.y1 <= bottom + 1.0) {
        return GutterVerdict::RuleAcross;
    }
    let rows = |side: &[&Atom]| -> Vec<(f32, f32)> {
        let mut rs: Vec<(f32, f32)> = side
            .iter()
            .filter_map(|x| match x {
                Atom::Segment { baseline, size, .. } => Some((*baseline, *size)),
                Atom::Frame(_) => None,
            })
            .collect();
        rs.sort_by(|a, b| a.0.total_cmp(&b.0));
        rs.dedup_by(|a, b| (a.0 - b.0).abs() < SAME_ROW * a.1.max(b.1));
        rs
    };
    let (lr, rr) = (rows(&left), rows(&right));
    let (small, other) = if lr.len() <= rr.len() { (&lr, &rr) } else { (&rr, &lr) };
    if small.is_empty() {
        return GutterVerdict::Cut;
    }
    // Cada lado con texto tiene que ser un flujo: las celdas de un encabezado, con su texto
    // centrado en dos o tres líneas, tampoco coinciden en altura, pero no se leen aparte.
    if !flow(&lr) || !flow(&rr) {
        return GutterVerdict::NotFlow { left: lr.len(), right: rr.len() };
    }
    let aligned = small.iter().filter(|(y, s)| other.iter().any(|(oy, os)| (y - oy).abs() < SAME_ROW * s.max(*os))).count();
    if (aligned as f32) < ALIGNED * small.len() as f32 { GutterVerdict::Cut } else { GutterVerdict::Aligned { aligned, of: small.len() } }
}

/// ¿Los renglones de un lado son un flujo de texto? Al menos `FLOW_ROWS`, y la mayoría de los
/// saltos entre renglones seguidos parecidos al salto típico (un interlineado regular).
fn flow(rows: &[(f32, f32)]) -> bool {
    if rows.len() < FLOW_ROWS {
        return false;
    }
    let steps: Vec<f32> = rows.windows(2).map(|w| w[1].0 - w[0].0).collect();
    let typical = median(steps.iter().copied()).unwrap_or(0.0);
    let regular = steps.iter().filter(|&&d| (d - typical).abs() <= FLOW_STEP * typical).count();
    regular as f32 >= FLOW_REGULAR * steps.len() as f32
}

/// Los marcos de la hoja (componentes de trazos conectados que cierran un rectángulo), los
/// de afuera nada más, y qué trazos son parte de alguno. Dos marcos pegados que comparten
/// un borde son uno; `size` (el tamaño de letra típico) mide qué tan pegados.
fn frames(strokes: &[Stroke], size: f32, stepped: bool) -> (Vec<BBox>, Vec<bool>) {
    let n = strokes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let touch = |a: &BBox, b: &BBox| a.x0 - TOUCH <= b.x1 && b.x0 - TOUCH <= a.x1 && a.y0 - TOUCH <= b.y1 && b.y0 - TOUCH <= a.y1;
    for i in 0..n {
        for j in i + 1..n {
            if touch(&strokes[i].bbox, &strokes[j].bbox) {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[a] = b;
            }
        }
    }
    let mut comps: Vec<Vec<usize>> = Vec::new();
    let mut index: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        let r = root(&mut parent, i);
        match index[r] {
            Some(c) => comps[c].push(i),
            None => {
                index[r] = Some(comps.len());
                comps.push(vec![i]);
            }
        }
    }

    let mut boxes: Vec<(BBox, Vec<usize>)> = Vec::new();
    for comp in comps.into_iter().filter(|c| c.len() >= 2) {
        let b = union(comp.iter().map(|&i| strokes[i].bbox));
        if b.width() < 10.0 || b.height() < 6.0 {
            continue;
        }
        // Cuánto de [lo, hi] cubren los intervalos.
        let cover = |mut iv: Vec<(f32, f32)>, lo: f32, hi: f32| {
            iv.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (mut covered, mut at) = (0.0, lo);
            for (a, z) in iv {
                let (a, z) = (a.max(at), z.min(hi));
                if z > a {
                    covered += z - a;
                    at = z;
                }
            }
            covered / (hi - lo).max(1.0)
        };
        let side = |horizontal: bool, at: f32| {
            let iv = comp
                .iter()
                .map(|&i| &strokes[i])
                .filter(|s| s.horizontal == horizontal)
                .filter(|s| if horizontal { ((s.bbox.y0 + s.bbox.y1) / 2.0 - at).abs() <= EDGE_TOL } else { ((s.bbox.x0 + s.bbox.x1) / 2.0 - at).abs() <= EDGE_TOL })
                .map(|s| if horizontal { (s.bbox.x0, s.bbox.x1) } else { (s.bbox.y0, s.bbox.y1) })
                .collect();
            if horizontal { cover(iv, b.x0, b.x1) } else { cover(iv, b.y0, b.y1) }
        };
        let sides = [side(true, b.y0), side(true, b.y1), side(false, b.x0), side(false, b.x1)];
        let closed = sides.iter().all(|&c| c >= EDGE_COVER);
        let stepped_ok = stepped && sides.iter().all(|&c| c >= STEP_SIDE) && sides.iter().sum::<f32>() >= 4.0 * STEP_MEAN;
        if closed || stepped_ok {
            boxes.push((b, comp));
        }
    }
    // Solo los de afuera: uno dentro de otro es parte de él.
    let within = |a: &BBox, b: &BBox| a.x0 >= b.x0 - TOUCH && a.x1 <= b.x1 + TOUCH && a.y0 >= b.y0 - TOUCH && a.y1 <= b.y1 + TOUCH;
    let outer: Vec<(BBox, Vec<usize>)> = boxes.iter().enumerate().filter(|(i, (a, _))| !boxes.iter().enumerate().any(|(j, (b, _))| *i != j && within(a, b) && !(within(b, a) && j > *i))).map(|(_, x)| x.clone()).collect();
    let mut framed = vec![false; n];
    for (b, comp) in &boxes {
        if outer.iter().any(|(o, _)| within(b, o)) {
            for &i in comp {
                framed[i] = true;
            }
        }
    }
    // Marcos pegados que comparten un borde son la misma grilla partida en recuadros: la
    // cabecera arriba y el cuerpo abajo con un borde vertical en común, o una columna al
    // costado con el borde de arriba o de abajo en común.
    let edges = |comp: &[usize], horizontal: bool| -> Vec<f32> {
        comp.iter()
            .map(|&i| &strokes[i])
            .filter(|s| s.horizontal == horizontal)
            .map(|s| if horizontal { (s.bbox.y0 + s.bbox.y1) / 2.0 } else { (s.bbox.x0 + s.bbox.x1) / 2.0 })
            .collect()
    };
    struct Group {
        bbox: BBox,
        xs: Vec<f32>,
        ys: Vec<f32>,
    }
    let mut groups: Vec<Group> = outer.iter().map(|(b, comp)| Group { bbox: *b, xs: edges(comp, false), ys: edges(comp, true) }).collect();
    groups.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0).then(a.bbox.x0.total_cmp(&b.bbox.x0)));
    let common = |a: &[f32], b: &[f32]| a.iter().any(|x| b.iter().any(|y| (x - y).abs() <= TOUCH));
    let joined = |a: &Group, b: &Group| {
        let (p, q) = (a.bbox, b.bbox);
        let dy = (q.y0 - p.y1).max(p.y0 - q.y1);
        let dx = (q.x0 - p.x1).max(p.x0 - q.x1);
        let stacked = (-TOUCH..=STACK_GAP * size).contains(&dy) && dx < 0.0 && common(&a.xs, &b.xs);
        let beside = (-TOUCH..=BESIDE * size).contains(&dx) && dy < 0.0 && common(&a.ys, &b.ys);
        stacked || beside
    };
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for i in 0..groups.len() {
            for j in i + 1..groups.len() {
                if joined(&groups[i], &groups[j]) {
                    let g = groups.remove(j);
                    groups[i].bbox = groups[i].bbox.union(g.bbox);
                    groups[i].xs.extend(g.xs);
                    groups[i].ys.extend(g.ys);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }
    let mut out: Vec<BBox> = groups.into_iter().map(|g| g.bbox).collect();
    out.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    (out, framed)
}

fn median(it: impl Iterator<Item = f32>) -> Option<f32> {
    let mut v: Vec<f32> = it.collect();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x0: f32, baseline: f32) -> Word {
        let w = 5.0 * text.chars().count() as f32;
        Word { text: text.into(), bbox: BBox { x0, y0: baseline - 10.0, x1: x0 + w, y1: baseline }, size: 10.0, bold: false, italic: false, confidence: None, font: "Arial".into(), color: [0, 0, 0], segs: vec![] }
    }

    fn line(words: &[(&str, f32)], baseline: f32) -> Line {
        Line { baseline, words: words.iter().map(|(t, x)| word(t, *x, baseline)).collect() }
    }

    fn stroke(x0: f32, y0: f32, x1: f32, y1: f32) -> Stroke {
        let bbox = BBox { x0, y0, x1, y1 };
        Stroke { bbox, horizontal: bbox.height() <= bbox.width(), filled: true, color: None }
    }

    /// Un rectángulo de cuatro trazos de medio punto.
    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Stroke> {
        vec![stroke(x0, y0, x1, y0 + 0.5), stroke(x0, y1 - 0.5, x1, y1), stroke(x0, y0, x0 + 0.5, y1), stroke(x1 - 0.5, y0, x1, y1)]
    }

    const PAGE: BBox = BBox { x0: 0.0, y0: 0.0, x1: 600.0, y1: 800.0 };

    fn texts(ls: &[Line]) -> Vec<String> {
        ls.iter().map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn one_column_page_is_one_region_with_the_same_lines() {
        let ls = vec![line(&[("Título", 50.0)], 50.0), line(&[("Caja", 50.0), ("1.000", 400.0), ("2.000", 500.0)], 100.0), line(&[("Bancos", 50.0), ("3.000", 400.0), ("4.000", 500.0)], 114.0), line(&[("Notas", 50.0)], 300.0)];
        let rs = segment(&ls, &[], PAGE);
        assert_eq!(rs.len(), 1);
        assert_eq!(texts(&rs[0].lines), texts(&ls));
        assert!(rs[0].frames.is_empty());
    }

    #[test]
    fn boxed_table_is_a_frame_and_text_below_stays_out() {
        let ls = vec![line(&[("Acciones", 60.0), ("7.625", 300.0)], 120.0), line(&[("Las", 60.0), ("notas", 80.0)], 200.0)];
        let rs = segment(&ls, &rect(50.0, 100.0, 400.0, 130.0), PAGE);
        assert_eq!(rs.len(), 1);
        assert_eq!(rs[0].frames.len(), 1);
        assert_eq!(texts(&rs[0].frames[0].lines), ["Acciones 7.625"]);
        assert_eq!(texts(&rs[0].lines), ["Las notas"]);
    }

    #[test]
    fn stacked_boxes_sharing_a_border_are_one_frame() {
        // La cabecera en un recuadro y el cuerpo en otro, con el mismo borde derecho.
        let ls = vec![line(&[("2026", 300.0)], 115.0), line(&[("Caja", 60.0), ("7.625", 300.0)], 140.0), line(&[("Fin", 60.0)], 300.0)];
        let mut strokes = rect(250.0, 100.0, 400.0, 120.0);
        strokes.extend(rect(50.0, 126.0, 400.0, 150.0));
        let rs = segment(&ls, &strokes, PAGE);
        assert_eq!(rs[0].frames.len(), 1);
        assert_eq!(texts(&rs[0].frames[0].lines), ["2026", "Caja 7.625"]);
    }

    #[test]
    fn a_boxed_row_that_continues_the_columns_above_is_not_a_frame() {
        let ls = vec![line(&[("Caja", 60.0), ("1.000", 300.0), ("2.000", 400.0)], 100.0), line(&[("Bancos", 60.0), ("3.000", 300.0), ("4.000", 400.0)], 114.0), line(&[("Total", 60.0), ("4.000", 300.0), ("6.000", 400.0)], 128.0)];
        let rs = segment(&ls, &rect(50.0, 116.0, 450.0, 131.0), PAGE);
        assert!(rs[0].frames.is_empty());
        assert_eq!(rs[0].lines.len(), 3);
    }

    #[test]
    fn a_boxed_column_that_continues_the_rows_beside_is_not_a_frame() {
        let ls: Vec<Line> = (0..4).map(|k| line(&[("Rubro", 60.0), ("1.000", 300.0), ("46%", 380.0)], 100.0 + 12.0 * k as f32)).collect();
        let rs = segment(&ls, &rect(370.0, 88.0, 410.0, 140.0), PAGE);
        assert!(rs[0].frames.is_empty());
    }

    #[test]
    fn a_boxed_column_beside_a_boxed_table_is_the_same_frame() {
        let mut ls: Vec<Line> = vec![line(&[("Estructura", 60.0)], 80.0)];
        ls.extend((0..4).map(|k| line(&[("Rubro", 60.0), ("1.000", 300.0), ("46%", 380.0)], 110.0 + 12.0 * k as f32)));
        let mut strokes = rect(55.0, 98.0, 340.0, 152.0);
        strokes.extend(rect(360.0, 98.0, 410.0, 152.0));
        let rs = segment(&ls, &strokes, PAGE);
        assert_eq!(rs[0].frames.len(), 1, "la tabla y su columna van juntas");
        assert_eq!(rs[0].frames[0].lines.len(), 4);
    }

    #[test]
    fn a_narrow_header_box_on_top_of_its_body_is_a_stepped_frame() {
        // Cabecera de x 300 a 500 pegada sobre el cuerpo de x 50 a 500.
        let ls = vec![line(&[("2026", 380.0)], 115.0), line(&[("Caja", 60.0), ("7.625", 400.0)], 135.0), line(&[("Fin", 60.0)], 300.0)];
        let mut strokes = rect(300.0, 100.0, 500.0, 120.0);
        strokes.extend(rect(50.0, 120.0, 500.0, 145.0));
        assert!(segment(&ls, &strokes, PAGE)[0].frames.is_empty(), "por defecto, solo rectángulos cerrados");
        let stepped = Options { stepped_frames: true, ..Options::default() };
        let (rs, _) = segment_with(&ls, &strokes, PAGE, stepped);
        assert_eq!(rs[0].frames.len(), 1);
        assert_eq!(texts(&rs[0].frames[0].lines), ["2026", "Caja 7.625"]);
    }

    #[test]
    fn a_box_around_the_whole_text_is_not_a_frame() {
        let ls = vec![line(&[("Hola", 60.0)], 120.0), line(&[("Chau", 60.0)], 200.0)];
        let rs = segment(&ls, &rect(20.0, 20.0, 580.0, 780.0), PAGE);
        assert!(rs.iter().all(|r| r.frames.is_empty()));
    }

    #[test]
    fn side_by_side_blocks_with_their_own_rows_read_left_then_right() {
        // Izquierda cada 12 puntos, derecha cada 17: no comparten renglones.
        let mut ls: Vec<Line> = Vec::new();
        for k in 0..4 {
            ls.push(line(&[("izq", 50.0)], 100.0 + 12.0 * k as f32));
            ls.push(line(&[("der", 350.0)], 103.0 + 17.0 * k as f32));
        }
        ls.sort_by(|a, b| a.baseline.total_cmp(&b.baseline));
        let rs = segment(&ls, &[], PAGE);
        assert_eq!(rs.len(), 2);
        assert!(texts(&rs[0].lines).iter().all(|t| t == "izq"));
        assert!(texts(&rs[1].lines).iter().all(|t| t == "der"));
        assert!(rs[0].cell.x1 <= rs[1].cell.x0);
    }

    #[test]
    fn rows_aligned_across_the_gap_stay_together() {
        // Etiqueta y valor en el mismo renglón: lo decide la estrategia, no la segmentación.
        let ls = vec![line(&[("Domicilio:", 50.0), ("Mayo", 350.0)], 100.0), line(&[("CUIT:", 50.0), ("30-7", 350.0)], 130.0)];
        assert_eq!(segment(&ls, &[], PAGE).len(), 1);
    }

    #[test]
    fn a_rule_across_the_gap_joins_both_sides() {
        let mut ls: Vec<Line> = Vec::new();
        for k in 0..4 {
            ls.push(line(&[("izq", 50.0)], 100.0 + 12.0 * k as f32));
            ls.push(line(&[("der", 350.0)], 103.0 + 17.0 * k as f32));
        }
        ls.sort_by(|a, b| a.baseline.total_cmp(&b.baseline));
        let rule = stroke(40.0, 120.0, 500.0, 120.5);
        assert_eq!(segment(&ls, &[rule], PAGE).len(), 1);
    }

    #[test]
    fn a_title_above_two_blocks_is_its_own_band() {
        let mut ls = vec![line(&[("Título", 50.0), ("largo", 300.0)], 60.0)];
        for k in 0..4 {
            ls.push(line(&[("izq", 50.0)], 100.0 + 12.0 * k as f32));
            ls.push(line(&[("der", 350.0)], 103.0 + 17.0 * k as f32));
        }
        ls.sort_by(|a, b| a.baseline.total_cmp(&b.baseline));
        let rs = segment(&ls, &[], PAGE);
        assert_eq!(rs.len(), 3);
        assert_eq!(texts(&rs[0].lines), ["Título largo"]);
        // Las regiones cubren la hoja sin superponerse.
        assert_eq!(rs[0].cell.y0, 0.0);
        assert_eq!(rs[2].cell.y1, 800.0);
    }
}

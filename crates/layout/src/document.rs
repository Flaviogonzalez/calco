//! Fase de documento: los layouts de cada superficie → un `Document`.
//!
//! Las superficies van en el orden del backend y, adentro de cada una, en su orden de
//! lectura. Una superficie que no se pudo resolver deja un bloque `gap` en su lugar. Después,
//! en este orden:
//!
//! 1. **Encabezados y pies de página.** Un texto que aparece igual (con los números como
//!    comodín, por el número de página) en el borde de arriba o de abajo de `REPEATED_ON`
//!    hojas o más sale del texto y va a los encabezados o pies de su sección.
//! 2. **Notas al pie.** Un párrafo chico en el pie de la hoja que empieza con la llamada de un
//!    superíndice del texto de esa hoja es la nota de esa llamada.
//! 3. **Secciones.** Hojas seguidas del mismo tamaño, con los márgenes y las columnas típicas
//!    de sus hojas.
//!
//! La jerarquía y los estilos no: los encabezados salen sin nivel y el host (`front`) los
//! decide sobre el documento entero, con los marcadores del backend, igual que para cualquier
//! otro formato. El layout de una hoja tampoco sabría qué tan grande es su título comparado
//! con los demás.

use ir::{BBox, Block, Document, Furniture, FurnitureOn, Hash, Info, Margins, Note, NotePlace, PageLayout, PageSize, Reason, Run, Script, Section, Source, TextBlock, merge_runs};
use std::collections::{BTreeMap, BTreeSet};

/// Lo que resolvió la fase local para una superficie.
pub type Local = Result<PageLayout, Reason>;

/// Un texto en el borde de tantas hojas o más es un encabezado o un pie de página.
const REPEATED_ON: usize = 3;
/// La franja de arriba y de abajo de la hoja donde viven los encabezados y los pies.
const EDGE: f32 = 0.15;
/// La franja de abajo donde se buscan las notas al pie.
const FOOT: f32 = 0.35;

/// `info` son las propiedades declaradas del archivo.
pub fn compose(origin: Hash, back: Option<Hash>, surfaces: Vec<Local>, info: &Info) -> Document {
    let mut pages: Vec<Option<(f32, f32, u8)>> = Vec::new();
    let mut blocks = Vec::new();
    for (i, s) in surfaces.into_iter().enumerate() {
        match s {
            Ok(page) => {
                pages.push(Some((page.width, page.height, page.columns)));
                blocks.extend(page.blocks);
            }
            Err(reason) => {
                pages.push(None);
                blocks.push(Block::Gap { reason, source: Source::whole(i as u32) });
            }
        }
    }

    let furniture = take_furniture(&mut blocks, &pages);
    let notes = take_footnotes(&mut blocks, &pages);
    let mut doc = Document::new(origin, back);
    doc.sections = sections(&blocks, &pages, furniture);
    doc.blocks = blocks;
    doc.notes = notes;
    doc.meta.authors = split(info.author.as_deref(), &[';']);
    doc.meta.keywords = split(info.keywords.as_deref(), &[',', ';']);
    doc.meta.subject = info.subject.clone();
    doc.meta.date = info.created.clone();
    doc
}

fn split(s: Option<&str>, by: &[char]) -> Vec<String> {
    s.map(|s| s.split(by).map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect()).unwrap_or_default()
}

/// La superficie y la caja de un bloque de una sola superficie.
fn place(b: &Block) -> Option<(u32, BBox)> {
    let s = b.source().first_surface()?;
    Some((s, b.source().bbox_on(s)?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Edge {
    Top,
    Bottom,
}

/// Un encabezado o pie: el bloque de la primera hoja donde aparece y en qué hojas está.
#[derive(Debug, Clone)]
struct Repeated {
    edge: Edge,
    block: Block,
    y: f32,
    surfaces: BTreeSet<u32>,
}

/// Saca del texto los encabezados y pies de página.
fn take_furniture(blocks: &mut Vec<Block>, pages: &[Option<(f32, f32, u8)>]) -> Vec<Repeated> {
    let key = |b: &Block| -> Option<(Edge, String)> {
        let t = b.text_block().filter(|t| t.angle.is_none())?;
        let (s, bbox) = place(b)?;
        let (_, h, _) = pages.get(s as usize).copied().flatten()?;
        let edge = if bbox.y1 <= EDGE * h {
            Edge::Top
        } else if bbox.y0 >= (1.0 - EDGE) * h {
            Edge::Bottom
        } else {
            return None;
        };
        let text: String = t.text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase().chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
        Some((edge, text))
    };
    let mut seen: BTreeMap<(Edge, String), BTreeSet<u32>> = BTreeMap::new();
    for b in blocks.iter() {
        if let (Some(k), Some((s, _))) = (key(b), place(b)) {
            seen.entry(k).or_default().insert(s);
        }
    }
    let mut out: Vec<Repeated> = Vec::new();
    let mut found: BTreeMap<(Edge, String), usize> = BTreeMap::new();
    blocks.retain(|b| {
        let Some(k) = key(b) else { return true };
        let Some(surfaces) = seen.get(&k).filter(|s| s.len() >= REPEATED_ON) else { return true };
        if !found.contains_key(&k) {
            let (_, bbox) = place(b).expect("tiene clave");
            found.insert(k.clone(), out.len());
            out.push(Repeated { edge: k.0, block: b.clone(), y: bbox.y0, surfaces: surfaces.clone() });
        }
        false
    });
    out
}

/// El texto de los tramos de un bloque, uno por tramo.
fn run_texts(t: &TextBlock) -> Vec<String> {
    let chars: Vec<char> = t.text.chars().collect();
    let mut at = 0;
    t.runs
        .iter()
        .map(|r| {
            let end = (at + r.len as usize).min(chars.len());
            let s: String = chars[at.min(end)..end].iter().collect();
            at = end;
            s
        })
        .collect()
}

/// Saca del texto las notas al pie y marca sus llamadas.
fn take_footnotes(blocks: &mut Vec<Block>, pages: &[Option<(f32, f32, u8)>]) -> Vec<Note> {
    // Las llamadas: (superficie, texto del superíndice) → (bloque, tramo).
    let mut calls: Vec<(u32, String, usize, usize)> = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        let (Some(t), Some((s, _))) = (b.text_block(), place(b)) else { continue };
        for (k, (r, text)) in t.runs.iter().zip(run_texts(t)).enumerate() {
            let marker = text.trim().trim_matches(|c| c == '(' || c == ')').to_string();
            if r.format.script == Script::Super && !marker.is_empty() && marker.chars().count() <= 3 {
                calls.push((s, marker, i, k));
            }
        }
    }
    if calls.is_empty() {
        return vec![];
    }
    let mut notes = Vec::new();
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    let mut marks: Vec<(usize, usize, String)> = Vec::new();
    let mut used: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (i, b) in blocks.iter().enumerate() {
        let Block::Paragraph(t) = b else { continue };
        let Some((s, bbox)) = place(b) else { continue };
        let Some((_, h, _)) = pages.get(s as usize).copied().flatten() else { continue };
        if bbox.y0 < (1.0 - FOOT) * h || t.angle.is_some() {
            continue;
        }
        // La llamada de esta hoja con la que empieza el párrafo.
        let head: String = t.text.trim_start_matches('(').chars().take_while(|c| c.is_alphanumeric() || *c == '*').collect();
        let Some(&(_, ref marker, bi, ri)) = calls.iter().find(|(cs, m, bi, ri)| *cs == s && *m == head && *bi != i && !used.contains(&(*bi, *ri))) else { continue };
        let rest: String = t.text.trim_start_matches('(').chars().skip(head.chars().count()).collect();
        if !(rest.is_empty() || rest.starts_with([' ', ')', '.', '-'])) {
            continue;
        }
        // Más chica que el texto que la llama.
        let body = blocks[bi].text_block().and_then(TextBlock::dominant).map_or(0.0, |f| f.size);
        if t.dominant().is_none_or(|f| f.size >= body) {
            continue;
        }
        let id = format!("n{}", notes.len() + 1);
        let skip = t.text.chars().count() - rest.trim_start_matches([' ', ')', '.', '-']).chars().count();
        notes.push(Note { id: id.clone(), place: NotePlace::Foot, blocks: vec![Block::Paragraph(cut(t.clone(), skip))], source: t.source.clone() });
        taken.insert(i);
        used.insert((bi, ri));
        marks.push((bi, ri, id));
        let _ = marker;
    }
    for (bi, ri, id) in marks {
        if let Some(t) = blocks[bi].text_block_mut() {
            t.runs[ri].note = Some(id);
        }
    }
    let mut k = 0;
    blocks.retain(|_| {
        k += 1;
        !taken.contains(&(k - 1))
    });
    notes
}

/// El bloque sin sus primeros `k` caracteres.
fn cut(mut t: TextBlock, k: usize) -> TextBlock {
    t.text = t.text.chars().skip(k).collect();
    let mut left = k as u32;
    let runs: Vec<Run> = t
        .runs
        .into_iter()
        .map(|mut r| {
            let c = r.len.min(left);
            r.len -= c;
            left -= c;
            r
        })
        .collect();
    t.runs = merge_runs(runs);
    t
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn r1(v: f32) -> f32 {
    (v * 2.0).round() / 2.0
}

/// Hojas seguidas del mismo tamaño forman una sección; una hoja sin resolver sigue en la
/// sección en que está.
fn sections(blocks: &[Block], pages: &[Option<(f32, f32, u8)>], furniture: Vec<Repeated>) -> Vec<Section> {
    let mut spans: Vec<(usize, usize, (f32, f32))> = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        let Some((w, h, _)) = p else {
            if let Some(last) = spans.last_mut() {
                last.1 = i + 1;
            }
            continue;
        };
        let size = (w.round(), h.round());
        match spans.last_mut() {
            Some(last) if last.2 == size => last.1 = i + 1,
            _ => spans.push((i, i + 1, size)),
        }
    }
    let first_block = |surface: usize| blocks.iter().position(|b| b.source().first_surface().is_some_and(|s| s as usize >= surface)).unwrap_or(blocks.len());
    let mut out: Vec<Section> = Vec::new();
    for (k, (from, to, (w, h))) in spans.into_iter().enumerate() {
        let at = if k == 0 { 0 } else { first_block(from) };
        if k > 0 && out.last().is_some_and(|s| s.from as usize >= at) {
            // Una sección sin bloques propios: sus hojas quedan en la anterior.
            continue;
        }
        // La caja del texto de cada hoja, sin los encabezados y pies que ya salieron.
        let mut sides: [Vec<f32>; 4] = Default::default();
        for s in from..to {
            let boxes = blocks.iter().filter(|b| b.text_block().is_none_or(|t| t.angle.is_none())).filter_map(|b| b.source().bbox_on(s as u32));
            if let Some(c) = boxes.reduce(BBox::union) {
                sides[0].push(c.y0);
                sides[1].push(w - c.x1);
                sides[2].push(h - c.y1);
                sides[3].push(c.x0);
            }
        }
        let [top, right, bottom, left] = sides.map(|v| r1(median(v).max(0.0)));
        let mut columns: Vec<u8> = pages[from..to].iter().flatten().map(|p| p.2).collect();
        columns.sort_unstable();
        let columns = columns.get(columns.len() / 2).copied().unwrap_or(1).max(1);
        let here: Vec<&Repeated> = furniture.iter().filter(|f| f.surfaces.iter().any(|&s| (from..to).contains(&(s as usize)))).collect();
        let furnish = |edge: Edge| {
            let mut fs: Vec<&&Repeated> = here.iter().filter(|f| f.edge == edge).collect();
            fs.sort_by(|a, b| a.y.total_cmp(&b.y));
            let mut out: Vec<Furniture> = Vec::new();
            for f in fs {
                // En las hojas pares solamente (la hoja 2 es la superficie 1).
                let on = if f.surfaces.iter().all(|s| s % 2 == 1) { FurnitureOn::Even } else { FurnitureOn::All };
                match out.iter_mut().find(|x| x.on == on) {
                    Some(x) => x.blocks.push(f.block.clone()),
                    None => out.push(Furniture { on, blocks: vec![f.block.clone()] }),
                }
            }
            out
        };
        out.push(Section { from: at as u32, page: PageSize { width: w, height: h }, margins: Margins { top, right, bottom, left }, columns, headers: furnish(Edge::Top), footers: furnish(Edge::Bottom) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{CharFormat, Heading, ParagraphFormat};

    fn text(text: &str, size: f32, surface: u32, y: f32) -> TextBlock {
        TextBlock::plain(text, "", ParagraphFormat::default(), CharFormat { size, ..Default::default() }, Source::on(surface, BBox { x0: 50.0, y0: y, x1: 300.0, y1: y + size }))
    }

    fn heading(t: &str, size: f32, surface: u32) -> Block {
        Block::Heading(Heading { level: 0, body: text(t, size, surface, 300.0) })
    }

    fn page(blocks: Vec<Block>) -> Local {
        Ok(PageLayout { width: 595.0, height: 842.0, columns: 1, blocks })
    }

    /// Compuesto y terminado por el host, como sale del engine.
    fn compose_(surfaces: Vec<Local>) -> Document {
        front::Front::new().finish(compose(Hash::of(b"pdf"), None, surfaces, &Info::default()), front::Declared::Toc(None))
    }

    #[test]
    fn hierarchy_is_of_the_document_not_the_page() {
        // Cada hoja tiene un solo encabezado y algo de cuerpo; en el documento, la portada es
        // el título y las dos notas, el mismo nivel.
        let body = |s| Block::Paragraph(text(&"x".repeat(300), 10.0, s, 400.0));
        let surfaces = vec![page(vec![heading("Memoria", 24.0, 0), body(0)]), page(vec![heading("Nota 1", 12.0, 1), body(1)]), page(vec![heading("Nota 2", 12.0, 2), body(2)])];
        let d = compose_(surfaces);
        assert_eq!(d.meta.title.as_ref().map(|t| t.text.as_str()), Some("Memoria"));
        assert!(matches!(&d.blocks[1], Block::Heading(h) if h.level == 1));
        assert!(matches!(&d.blocks[3], Block::Heading(h) if h.level == 1));
        assert_eq!(d.check(), Vec::<String>::new());
    }

    #[test]
    fn unresolved_surface_is_a_gap_in_its_place() {
        let surfaces = vec![page(vec![heading("A", 16.0, 0)]), Err(Reason::PageCorrupt), page(vec![heading("B", 16.0, 2)])];
        let d = compose_(surfaces);
        assert!(d.blocks.iter().any(|b| matches!(b, Block::Gap { reason: Reason::PageCorrupt, source } if *source == Source::whole(1))));
        assert_eq!(d.sections.len(), 1, "la hoja sin resolver sigue en la sección");
    }

    #[test]
    fn repeated_top_text_is_a_header_and_page_numbers_a_footer() {
        let surfaces: Vec<Local> = (0..4)
            .map(|s| {
                page(vec![
                    Block::Paragraph(text("PGA VALORES S.A.", 9.0, s, 30.0)),
                    Block::Paragraph(text("Texto del cuerpo de la hoja", 10.0, s, 400.0)),
                    Block::Paragraph(text(&format!("Página {}", s + 1), 8.0, s, 800.0)),
                ])
            })
            .collect();
        let d = compose_(surfaces);
        assert_eq!(d.blocks.len(), 4, "solo queda el cuerpo");
        let s = &d.sections[0];
        assert_eq!(s.headers[0].blocks[0].plain_text(), "PGA VALORES S.A.");
        assert_eq!(s.footers[0].blocks[0].plain_text(), "Página 1");
        assert_eq!((s.margins.top, s.margins.left), (400.0, 50.0));
        assert_eq!(d.check(), Vec::<String>::new());
    }

    #[test]
    fn a_small_paragraph_at_the_foot_starting_with_a_call_is_its_note() {
        let mut called = text("Moneda homogénea1", 10.0, 0, 300.0);
        called.runs = vec![Run::new(16, CharFormat::default()), Run::new(1, CharFormat { script: Script::Super, size: 6.0, ..Default::default() })];
        let note = text("1 Reexpresada por inflación.", 7.0, 0, 780.0);
        let d = compose_(vec![page(vec![Block::Paragraph(called), Block::Paragraph(note)])]);
        assert_eq!(d.notes.len(), 1);
        assert_eq!(d.notes[0].blocks[0].plain_text(), "Reexpresada por inflación.");
        assert_eq!(d.blocks.len(), 1);
        let t = d.blocks[0].text_block().unwrap();
        assert_eq!(t.runs[1].note.as_deref(), Some("n1"));
        assert_eq!(d.check(), Vec::<String>::new());
    }
}

//! Lo que el host le hace a todo frontend antes de guardarlo, venga de un adaptador (un docx
//! ya trae su estructura) o de un reconstructor (un PDF la deduce de cómo se ve):
//!
//! 1. **Jerarquía.** `outline` decide el papel de cada encabezado sobre el documento entero,
//!    con lo que declaró quien lo produjo: los papeles de un adaptador o los marcadores de un
//!    backend. El título y los subtítulos pasan a `meta` y las secciones se corren. Un
//!    encabezado fuera del cuerpo (en un encabezado o pie de página, una nota, una celda) no
//!    es parte de la estructura: si nadie le dio nivel, queda como párrafo.
//! 2. **Estilos**, inferidos ([`styles`]) si el formato no declara ninguno: los encabezados de
//!    un mismo nivel comparten el suyo, así que van después de la jerarquía.
//!
//! Así ningún adaptador depende de `outline`: declara y el host decide, igual para todos.

pub mod styles;

use ir::{Block, Declarations, Document, Toc};
use outline::Rules;

/// Lo que declaró quien produjo el documento sobre su jerarquía.
pub enum Declared<'a> {
    /// Un adaptador que entrega el frontend: su estructura es la que vale, y solo se acota.
    Roles(&'a Declarations),
    /// Un reconstructor: lo que no marcan los marcadores, lo deducen las reglas.
    Toc(Option<&'a Toc>),
}

pub struct Front {
    name: String,
    /// Las reglas para lo reconstruido.
    rules: Rules,
}

impl Front {
    pub fn new() -> Self {
        Self::with_rules(Rules::standard())
    }

    /// Con otras reglas para lo reconstruido, para medir qué aporta cada una.
    pub fn with_rules(rules: Rules) -> Self {
        Front { name: format!("front@{}", env!("CARGO_PKG_VERSION")), rules }
    }

    /// Nombre con versión, para el linaje.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn finish(&self, mut doc: Document, declared: Declared) -> Document {
        let resolved = match declared {
            Declared::Roles(roles) => outline::resolve(&mut doc.blocks, &mut doc.meta, roles, &Rules::declared()),
            Declared::Toc(toc) => {
                if let Some(toc) = toc {
                    outline::declare(&mut doc.blocks, toc);
                }
                outline::resolve(&mut doc.blocks, &mut doc.meta, &Declarations::new(), &self.rules)
            }
        };
        // Lo que pasó a `meta` ya no está entre los bloques: cada sección empieza antes.
        for s in &mut doc.sections {
            s.from = outline::shift(s.from as usize, &resolved.moved) as u32;
            for f in s.headers.iter_mut().chain(s.footers.iter_mut()) {
                undecided_to_paragraphs(&mut f.blocks);
            }
        }
        // Una sección que solo tenía lo que pasó a `meta` (una portada con su propia hoja)
        // queda sin bloques y empieza donde empieza la siguiente: sale, y la siguiente toma
        // su lugar (con el mismo `from`).
        let starts: Vec<u32> = doc.sections.iter().map(|s| s.from).collect();
        let mut k = 0;
        doc.sections.retain(|_| {
            k += 1;
            starts.get(k) != Some(&starts[k - 1])
        });
        undecided_to_paragraphs(&mut doc.blocks);
        for n in &mut doc.notes {
            undecided_to_paragraphs(&mut n.blocks);
        }
        if doc.styles.is_empty() {
            styles::infer(&mut doc);
        }
        doc
    }
}

/// Un encabezado sin nivel (el layout de una hoja no lo sabe, y `outline` solo decide los del
/// cuerpo) pasa a párrafo, a cualquier profundidad.
fn undecided_to_paragraphs(blocks: &mut [Block]) {
    for b in blocks {
        match b {
            Block::Heading(h) if h.level == 0 => {
                let body = h.body.clone();
                *b = Block::Paragraph(body);
            }
            Block::List(l) => l.items.iter_mut().for_each(|i| undecided_to_paragraphs(i)),
            Block::Table(t) => {
                for r in t.head.iter_mut().chain(t.rows.iter_mut()).chain(t.foot.iter_mut()) {
                    for c in &mut r.cells {
                        undecided_to_paragraphs(&mut c.blocks);
                    }
                }
                undecided_to_paragraphs(&mut t.caption);
            }
            Block::Figure(f) => undecided_to_paragraphs(&mut f.caption),
            Block::Paragraph(_) | Block::Heading(_) | Block::Rule { .. } | Block::Gap { .. } => {}
        }
    }
}

impl Default for Front {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{BBox, CharFormat, Furniture, FurnitureOn, Hash, Heading, Margins, PageSize, ParagraphFormat, Section, Source, TextBlock};

    fn text(t: &str, size: f32, y: f32) -> TextBlock {
        TextBlock::plain(t, "", ParagraphFormat::default(), CharFormat { size, ..Default::default() }, Source::on(0, BBox { x0: 50.0, y0: y, x1: 300.0, y1: y + size }))
    }

    /// Lo que deja un reconstructor: un encabezado sin nivel en el cuerpo y otro en el
    /// encabezado de página.
    #[test]
    fn undecided_headings_outside_the_body_become_paragraphs() {
        let mut d = Document::new(Hash::of(b"pdf"), None);
        d.blocks = vec![Block::Heading(Heading { level: 0, body: text("Nota 1", 12.0, 300.0) }), Block::Paragraph(text(&"x".repeat(200), 10.0, 400.0))];
        let header = Furniture { on: FurnitureOn::All, blocks: vec![Block::Heading(Heading { level: 0, body: text("PGA VALORES S.A.", 14.0, 30.0) })] };
        d.sections = vec![Section { from: 0, page: PageSize { width: 595.0, height: 842.0 }, margins: Margins { top: 72.0, right: 72.0, bottom: 72.0, left: 72.0 }, columns: 1, headers: vec![header], footers: vec![] }];
        let d = Front::new().finish(d, Declared::Toc(None));
        assert!(matches!(&d.sections[0].headers[0].blocks[0], Block::Paragraph(t) if t.text == "PGA VALORES S.A."));
        assert_eq!(d.check(), Vec::<String>::new());
    }

    /// Un docx con la portada en su propia sección: título y subtítulo pasan a `meta` y la
    /// sección de la portada queda vacía.
    #[test]
    fn a_cover_section_left_empty_by_the_title_goes_away() {
        use ir::Role;
        let section = |from, width| Section { from, page: PageSize { width, height: 842.0 }, margins: Margins::default(), columns: 1, headers: vec![], footers: vec![] };
        let p = |t: &str| Block::Paragraph(TextBlock::plain(t, "", ParagraphFormat::default(), CharFormat::default(), Source::element(0)));
        let mut d = Document::new(Hash::of(b"docx"), None);
        d.blocks = vec![p("Memoria"), p("Ejercicio 2026"), p("Texto"), p("Más texto")];
        d.sections = vec![section(0, 500.0), section(2, 595.0), section(3, 842.0)];
        let declared = Declarations::from([(0, Role::Title), (1, Role::Subtitle)]);
        let d = Front::new().finish(d, Declared::Roles(&declared));
        let got: Vec<(u32, f32)> = d.sections.iter().map(|s| (s.from, s.page.width)).collect();
        assert_eq!(got, [(0, 595.0), (1, 842.0)]);
        assert_eq!(d.check(), Vec::<String>::new());
    }
}

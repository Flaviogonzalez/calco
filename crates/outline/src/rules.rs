//! Las reglas de [`Rules::standard`](crate::Rules::standard), en su orden.

use crate::{Class, Outline, Role, Rule};
use ir::MAX_LEVEL;
use std::collections::{BTreeSet, HashMap};

/// Lo que declaró el adaptador manda. Un nivel declarado más hondo que `MAX_LEVEL` (Word
/// tiene nueve) queda en el último.
pub struct Declared;

impl Rule for Declared {
    fn name(&self) -> &'static str {
        "declared"
    }

    fn apply(&self, o: &mut Outline) {
        for c in &mut o.candidates {
            if let Some(d) = c.declared {
                c.role = Some(match d {
                    Role::Heading(l) => Role::Heading(l.clamp(1, MAX_LEVEL)),
                    r => r,
                });
            }
        }
    }
}

/// Un texto que aparece igual en tantas hojas o más es mobiliario de página.
const REPEATED_ON: usize = 3;

/// Lo que se repite igual en `REPEATED_ON` hojas o más (el nombre de la empresa arriba de
/// cada hoja, la firma del auditor abajo) no es estructura: es mobiliario de página, como el
/// encabezado y el pie de un docx. Compara el texto sin mayúsculas ni espacios de más, no lo
/// que dice.
pub struct Repeated;

impl Rule for Repeated {
    fn name(&self) -> &'static str {
        "repeated"
    }

    fn apply(&self, o: &mut Outline) {
        let key = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let mut surfaces: HashMap<String, BTreeSet<u32>> = HashMap::new();
        for c in o.candidates.iter().filter(|c| c.role.is_none()) {
            if let Some(s) = c.surface {
                surfaces.entry(key(&c.text)).or_default().insert(s);
            }
        }
        for c in o.candidates.iter_mut().filter(|c| c.role.is_none()) {
            if surfaces.get(&key(&c.text)).is_some_and(|s| s.len() >= REPEATED_ON) {
                c.role = Some(Role::Body);
            }
        }
    }
}

/// Dos tamaños a menos de un 5% son la misma clase: el redondeo a medio punto y el OCR
/// mueven el tamaño relativo entre hojas que en el original son iguales.
const SAME_CLASS: f32 = 1.05;

/// Agrupa por tamaño los encabezados que todavía no tienen papel, del más grande al más
/// chico. Un tamaño entra en la clase anterior si está a menos de `SAME_CLASS` de su tope.
pub struct SizeClasses;

impl Rule for SizeClasses {
    fn name(&self) -> &'static str {
        "size_classes"
    }

    fn apply(&self, o: &mut Outline) {
        let mut free: Vec<usize> = (0..o.candidates.len()).filter(|&i| o.candidates[i].role.is_none()).collect();
        free.sort_by(|&a, &b| o.candidates[b].size.total_cmp(&o.candidates[a].size).then(a.cmp(&b)));
        let mut classes: Vec<Class> = Vec::new();
        for i in free {
            let size = o.candidates[i].size;
            match classes.last_mut() {
                Some(c) if size * SAME_CLASS >= c.size => c.members.push(i),
                _ => classes.push(Class { size, members: vec![i] }),
            }
        }
        o.classes = classes;
    }
}

/// La portada: las clases más grandes que cualquier tamaño que se repite en el documento, y
/// que solo aparecen en la primera hoja con encabezados. La más grande es el título y las
/// demás, subtítulos. Un título que aparece una sola vez no es un nivel de la estructura.
///
/// Si ningún tamaño se repite en más de una hoja (un documento de una hoja), no hay contra
/// qué comparar y la regla no hace nada.
pub struct CoverTitle;

impl Rule for CoverTitle {
    fn name(&self) -> &'static str {
        "cover_title"
    }

    fn apply(&self, o: &mut Outline) {
        let Some(cover) = o.candidates.iter().filter_map(|c| c.surface).min() else { return };
        let Some(recurring) = o.classes.iter().position(|c| o.surfaces(c).len() >= 2) else { return };
        // Las clases están de mayor a menor: las anteriores a la primera que se repite.
        let on_cover: Vec<usize> = (0..recurring).filter(|&i| o.surfaces(&o.classes[i]).iter().all(|&s| s == cover)).collect();
        for (k, &i) in on_cover.iter().enumerate() {
            let role = if k == 0 { Role::Title } else { Role::Subtitle };
            for &m in &o.classes[i].members {
                o.candidates[m].role = Some(role);
            }
        }
        for i in on_cover.into_iter().rev() {
            o.classes.remove(i);
        }
    }
}

/// A lo sumo las clases que entran en `MAX_LEVEL` niveles debajo de lo declarado: mientras
/// sobren, junta las dos vecinas de tamaño más parecido. Así se pierden las distinciones más
/// finas y se conservan las más marcadas.
pub struct Cap;

impl Rule for Cap {
    fn name(&self) -> &'static str {
        "cap"
    }

    fn apply(&self, o: &mut Outline) {
        while o.classes.len() > o.free_levels() {
            let closest = (0..o.classes.len() - 1).min_by(|&a, &b| ratio(&o.classes, a).total_cmp(&ratio(&o.classes, b))).unwrap();
            let next = o.classes.remove(closest + 1);
            o.classes[closest].members.extend(next.members);
        }
    }
}

/// Cuánto más grande es la clase `i` que la siguiente.
fn ratio(classes: &[Class], i: usize) -> f32 {
    classes[i].size / classes[i + 1].size
}

#[cfg(test)]
mod tests {
    use crate::*;

    /// `(tamaño, superficie)` de cada encabezado, sin nada declarado.
    fn outline(hs: &[(f32, u32)]) -> Outline {
        let candidates = hs
            .iter()
            .enumerate()
            .map(|(i, &(size, s))| Candidate { block: i, surface: Some(s), size, bold: true, text: format!("h{i}"), declared: None, role: None })
            .collect();
        Outline { candidates, classes: vec![] }
    }

    fn run(rules: Rules, o: &mut Outline) {
        rules.run(o);
    }

    fn sizes(o: &Outline) -> Vec<f32> {
        o.classes.iter().map(|c| c.size).collect()
    }

    fn roles(o: &Outline) -> Vec<Option<Role>> {
        o.candidates.iter().map(|c| c.role).collect()
    }

    #[test]
    fn declared_wins_and_deep_levels_stop_at_max() {
        let mut o = outline(&[(1.6, 0), (1.2, 1)]);
        o.candidates[0].declared = Some(Role::Heading(9));
        run(Rules::new().rule(Declared).rule(SizeClasses), &mut o);
        assert_eq!(o.candidates[0].role, Some(Role::Heading(MAX_LEVEL)));
        assert_eq!(o.classes.len(), 1, "lo declarado no entra en las clases");
        assert_eq!(o.classes[0].members, [1]);
    }

    #[test]
    fn text_repeated_on_three_pages_is_page_furniture() {
        let mut o = outline(&[(1.6, 0), (1.6, 1), (1.6, 2), (1.2, 1)]);
        for i in 0..3 {
            o.candidates[i].text = ["YPF ENERGÍA S.A.", "ypf  energía s.a.", "YPF ENERGÍA S.A."][i].into();
        }
        run(Rules::new().rule(Repeated).rule(SizeClasses), &mut o);
        assert_eq!(roles(&o)[..3], [Some(Role::Body); 3]);
        assert_eq!(sizes(&o), [1.2], "solo queda la estructura");
    }

    #[test]
    fn close_sizes_share_a_class() {
        let mut o = outline(&[(1.6, 0), (1.55, 1), (1.2, 1), (1.0, 2)]);
        run(Rules::new().rule(SizeClasses), &mut o);
        assert_eq!(sizes(&o), [1.6, 1.2, 1.0]);
        assert_eq!(o.classes[0].members, [0, 1]);
    }

    #[test]
    fn cover_sizes_above_the_recurring_ones_are_title_and_subtitles() {
        // Portada: 2,9 y 2,0 solo en la hoja 0. Después, 1,4 y 1,2 se repiten.
        let mut o = outline(&[(2.9, 0), (2.0, 0), (1.4, 0), (1.4, 3), (1.2, 3), (1.2, 7)]);
        run(Rules::new().rule(SizeClasses).rule(CoverTitle), &mut o);
        assert_eq!(roles(&o)[..2], [Some(Role::Title), Some(Role::Subtitle)]);
        assert_eq!(sizes(&o), [1.4, 1.2], "lo que sigue es la jerarquía");
    }

    #[test]
    fn big_size_outside_the_cover_is_not_a_title() {
        // 2,5 está en la hoja 5, no en la portada: es una sección, no el título.
        let mut o = outline(&[(1.4, 0), (2.5, 5), (1.4, 3)]);
        run(Rules::new().rule(SizeClasses).rule(CoverTitle), &mut o);
        assert_eq!(roles(&o), [None, None, None]);
        assert_eq!(sizes(&o), [2.5, 1.4]);
    }

    #[test]
    fn single_page_has_nothing_to_compare_against() {
        let mut o = outline(&[(2.6, 0), (2.2, 0), (1.8, 0)]);
        run(Rules::new().rule(SizeClasses).rule(CoverTitle), &mut o);
        assert_eq!(roles(&o), [None, None, None]);
        assert_eq!(o.classes.len(), 3);
    }

    #[test]
    fn cap_merges_the_closest_neighbours() {
        // 8 clases separadas por más de un 5%. Primero se juntan 1,12 y 1,06 (5,7%); después,
        // 1,2 con lo que quedó de 1,12 (7,1%).
        let mut o = outline(&[(2.0, 1), (1.6, 1), (1.4, 1), (1.3, 1), (1.2, 1), (1.12, 1), (1.06, 1), (1.0, 1)]);
        run(Rules::new().rule(SizeClasses), &mut o);
        assert_eq!(o.classes.len(), 8);
        Cap.apply(&mut o);
        assert_eq!(sizes(&o), [2.0, 1.6, 1.4, 1.3, 1.2, 1.0]);
    }

    #[test]
    fn undeclared_headings_go_below_the_declared_ones() {
        // "Nota 1" está declarada como nivel 2 (un marcador); lo demás va del 3 en adelante,
        // y como solo quedan 4 niveles, las 5 clases se juntan en 4.
        let mut o = outline(&[(1.3, 1), (2.0, 1), (1.6, 1), (1.4, 1), (1.2, 1), (1.0, 1)]);
        o.candidates[0].declared = Some(Role::Heading(2));
        run(Rules::new().rule(Declared).rule(SizeClasses).rule(Cap), &mut o);
        assert_eq!((o.declared_depth(), o.free_levels(), o.classes.len()), (2, 4, 4));
    }

    #[test]
    fn toc_entries_declare_the_blocks_they_name() {
        use ir::{BBox, Block, CharFormat, Meta, ParagraphFormat, Source, TextBlock, Toc, TocEntry};
        let t = |text: &str, surface: u32| TextBlock::plain(text, "cuerpo", ParagraphFormat::default(), CharFormat::default(), Source::on(surface, BBox { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }));
        let h = |text: &str, surface: u32| Block::Heading(ir::Heading { level: 0, body: t(text, surface) });
        // "NOTA 1 - CRITERIOS." en la hoja 3 es un párrafo para el layout; el marcador dice
        // que es una sección. La misma frase en la hoja 0 (el índice) no es el destino.
        let mut blocks = vec![Block::Paragraph(t("Nota 1 - Criterios", 0)), Block::Paragraph(t("NOTA 1 - CRITERIOS.", 3)), h("Otra", 3)];
        let toc = Toc { entries: vec![TocEntry { title: "Nota 1 -  Criterios".into(), level: 1, target: Some(ir::Region::Surface { surface: 3, bbox: None }) }] };
        assert_eq!(declare(&mut blocks, &toc), 1);
        // Un marcador con forma de frase no se declara aunque coincida con un bloque.
        let mut notes = vec![Block::Paragraph(t("(3) Nota 37.", 3))];
        let footnote = Toc { entries: vec![TocEntry { title: "(3) Nota 37.".into(), level: 2, target: None }] };
        assert_eq!(declare(&mut notes, &footnote), 0);
        assert!(matches!(&blocks[0], Block::Paragraph(_)));
        assert!(matches!(&blocks[1], Block::Heading(h) if h.level == 1));
        resolve(&mut blocks, &mut Meta::default(), &Declarations::new(), &Rules::standard());
        assert!(matches!(&blocks[1], Block::Heading(h) if h.level == 1), "lo declarado se respeta");
        assert!(matches!(&blocks[2], Block::Heading(h) if h.level == 2), "lo demás va debajo");
    }

    #[test]
    fn resolve_writes_roles_and_moves_the_title_to_meta() {
        use ir::{BBox, Block, CharFormat, Meta, ParagraphFormat, Source, TextBlock};
        let h = |text: &str, size: f32, surface: u32| {
            let char = CharFormat { bold: true, size, ..Default::default() };
            Block::Heading(ir::Heading { level: 0, body: TextBlock::plain(text, "x", ParagraphFormat::default(), char, Source::on(surface, BBox { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 })) })
        };
        // El cuerpo de cada hoja es de 10 puntos: lo marca un párrafo largo.
        let body = |surface: u32| Block::Paragraph(TextBlock::plain("x".repeat(400), "x", ParagraphFormat::default(), CharFormat::default(), Source::on(surface, BBox { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 })));
        let mut blocks = vec![h("Estados contables", 25.0, 0), body(0), h("Nota 1", 13.0, 1), body(1), h("Nota 2", 13.0, 2), h("Criterios", 11.0, 2), body(2)];
        let mut meta = Meta::default();
        let r = resolve(&mut blocks, &mut meta, &Declarations::new(), &Rules::standard());
        assert_eq!(meta.title.as_ref().map(|t| t.text.as_str()), Some("Estados contables"));
        assert_eq!(r.moved, [0]);
        assert_eq!(shift(2, &r.moved), 1);
        let got: Vec<(&str, u8)> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Heading(h) => Some((h.body.text.as_str(), h.level)),
                _ => None,
            })
            .collect();
        assert_eq!(got, [("Nota 1", 1), ("Nota 2", 1), ("Criterios", 2)]);
    }

    #[test]
    fn a_declared_title_paragraph_goes_to_meta() {
        use ir::{Block, CharFormat, Meta, ParagraphFormat, Source, TextBlock};
        let p = |text: &str| Block::Paragraph(TextBlock::plain(text, "x", ParagraphFormat::default(), CharFormat::default(), Source::element(0)));
        let mut blocks = vec![p("Memoria"), p("Ejercicio 2026"), p("Texto")];
        let declared = Declarations::from([(0, Role::Title), (1, Role::Subtitle)]);
        let mut meta = Meta::default();
        resolve(&mut blocks, &mut meta, &declared, &Rules::new().rule(Declared));
        assert_eq!((meta.title.unwrap().text, meta.subtitle.unwrap().text), ("Memoria".into(), "Ejercicio 2026".into()));
        assert_eq!(blocks.len(), 1);
    }
}

//! Jerarquía de un documento: cuál es el título, qué lo acompaña en la portada y en qué
//! nivel de la estructura va cada encabezado.
//!
//! Un docx o un EPUB la declaran (estilos "Título 2", `h2`); un PDF casi nunca, y hay que
//! deducirla de cómo se ve. Las dos cosas pasan por acá: lo declarado entra como `declared`
//! y las reglas solo deciden lo que nadie declaró. Así cada adaptador entrega la misma
//! jerarquía: título y subtítulos aparte, y a lo sumo `MAX_LEVEL` niveles.
//!
//! Las reglas corren en orden sobre un [`Outline`] y cada una es chica y se prueba sola. Una
//! regla nueva se suma a [`Rules::standard`]; `examples/report.rs` corre las reglas sobre
//! documentos del store y permite apagar cualquiera para ver qué aporta.
//!
//! Lo corre el host sobre todo frontend, no cada adaptador: el adaptador solo declara papeles
//! ([`ir::Declarations`]). El estado de las reglas es serializable y tiene esquema
//! (`schema/outline.schema.json`), así que una regla se puede probar o escribir fuera de este
//! crate con la misma entrada y la misma salida.

mod rules;

pub use ir::{Declarations, Role};
pub use rules::{Cap, CoverTitle, Declared, Repeated, SizeClasses};

use ir::{Block, Heading, MAX_LEVEL, Meta, Region, Run, Text, TextBlock, merge_runs};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// Un encabezado del documento, con lo que las reglas pueden mirar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    /// Su índice entre los bloques del documento.
    pub block: usize,
    /// La primera superficie de donde sale, si sale de una.
    pub surface: Option<u32>,
    /// Tamaño de letra relativo al cuerpo de su hoja (1 = cuerpo).
    pub size: f32,
    pub bold: bool,
    pub text: String,
    /// Lo que declaró el adaptador, si declaró algo.
    pub declared: Option<Role>,
    /// Lo que decidieron las reglas hasta ahora.
    pub role: Option<Role>,
}

/// Encabezados sin rol todavía, de tamaño parecido.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Class {
    /// El tamaño más grande de la clase.
    pub size: f32,
    /// Índices en `Outline::candidates`.
    pub members: Vec<usize>,
}

/// El estado sobre el que trabajan las reglas: lo que entra a cada una y lo que sale.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Outline {
    pub candidates: Vec<Candidate>,
    /// De la más grande a la más chica. Al final, la clase `i` es el nivel `i + 1`.
    pub classes: Vec<Class>,
}

impl Outline {
    /// Las superficies en las que aparece una clase.
    pub fn surfaces(&self, class: &Class) -> BTreeSet<u32> {
        class.members.iter().filter_map(|&m| self.candidates[m].surface).collect()
    }

    /// El nivel declarado más hondo (0 si no se declaró ninguno). Lo que nadie declaró va
    /// debajo: los marcadores de un PDF suelen cubrir solo las secciones principales.
    pub fn declared_depth(&self) -> u8 {
        self.candidates
            .iter()
            .filter_map(|c| match c.role {
                Some(Role::Heading(l)) if c.declared.is_some() => Some(l),
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }

    /// Cuántas clases entran debajo de lo declarado.
    pub fn free_levels(&self) -> usize {
        (MAX_LEVEL - self.declared_depth().min(MAX_LEVEL - 1)) as usize
    }
}

pub trait Rule {
    fn name(&self) -> &'static str;
    fn apply(&self, outline: &mut Outline);
}

/// Las reglas, en orden de ejecución.
pub struct Rules(Vec<Box<dyn Rule>>);

impl Rules {
    pub fn new() -> Self {
        Rules(Vec::new())
    }

    pub fn rule(mut self, rule: impl Rule + 'static) -> Self {
        self.0.push(Box::new(rule));
        self
    }

    /// Lo declarado primero; después se descarta lo que se repite en cada hoja, y lo que
    /// queda se ordena por tamaño: clases, título de portada y tope de niveles.
    pub fn standard() -> Self {
        Rules::new().rule(Declared).rule(Repeated).rule(SizeClasses).rule(CoverTitle).rule(Cap)
    }

    /// Solo lo declarado, para un formato que ya trae su estructura (un docx): no se adivina
    /// nada que el formato no declare, pero los niveles quedan acotados igual que en el resto.
    pub fn declared() -> Self {
        Rules::new().rule(Declared)
    }

    /// Sin la regla `name`, para medir qué aporta.
    pub fn without(mut self, name: &str) -> Self {
        self.0.retain(|r| r.name() != name);
        self
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|r| r.name()).collect()
    }

    pub fn run(&self, outline: &mut Outline) {
        for r in &self.0 {
            r.apply(outline);
        }
    }
}

impl Default for Rules {
    fn default() -> Self {
        Self::new()
    }
}

/// El tamaño del cuerpo de cada superficie (o del documento, para lo que no sale de una):
/// el tamaño que más caracteres visibles ocupa entre párrafos, encabezados y celdas
/// horizontales, redondeado a medio punto.
fn body_sizes(blocks: &[Block]) -> HashMap<Option<u32>, f32> {
    let mut count: HashMap<Option<u32>, HashMap<i32, usize>> = HashMap::new();
    let mut add = |surface: Option<u32>, t: &TextBlock| {
        if t.angle.is_some() {
            return;
        }
        let chars: Vec<char> = t.text.chars().collect();
        let mut at = 0;
        for r in &t.runs {
            let end = (at + r.len as usize).min(chars.len());
            let inked = chars[at.min(end)..end].iter().filter(|c| !c.is_whitespace()).count();
            *count.entry(surface).or_default().entry((r.format.size * 2.0).round() as i32).or_default() += inked;
            at = end;
        }
    };
    fn walk(blocks: &[Block], add: &mut dyn FnMut(Option<u32>, &TextBlock)) {
        for b in blocks {
            match b {
                Block::Paragraph(t) => add(t.source.first_surface(), t),
                Block::Heading(h) => add(h.body.source.first_surface(), &h.body),
                Block::Table(t) => {
                    for c in t.all_rows().flat_map(|r| &r.cells) {
                        walk(&c.blocks, add);
                    }
                }
                Block::List(l) => {
                    for i in &l.items {
                        walk(i, add);
                    }
                }
                _ => {}
            }
        }
    }
    walk(blocks, &mut add);
    count
        .into_iter()
        .filter_map(|(s, sizes)| sizes.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(k, _)| (s, k as f32 / 2.0)))
        .collect()
}

/// Los encabezados de `blocks` y lo que `declared` nombra. Un `heading` con nivel cuenta como
/// declarado; con nivel 0, lo deciden las reglas.
pub fn candidates(blocks: &[Block], declared: &Declarations) -> Vec<Candidate> {
    let bodies = body_sizes(blocks);
    blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let (t, from_block) = match b {
                Block::Heading(h) => (&h.body, (h.level > 0).then_some(Role::Heading(h.level))),
                Block::Paragraph(t) if declared.contains_key(&i) => (t, None),
                _ => return None,
            };
            let surface = t.source.first_surface();
            let d = t.dominant();
            let size = d.map_or(1.0, |f| {
                let body = bodies.get(&surface).copied().filter(|b| *b > 0.0).unwrap_or(f.size.max(1.0));
                (((f.size * 2.0).round() / 2.0 / body) * 100.0).round() / 100.0
            });
            let bold = d.is_some_and(|f| f.bold);
            Some(Candidate { block: i, surface, size, bold, text: t.text.clone(), declared: declared.get(&i).copied().or(from_block), role: None })
        })
        .collect()
}

/// Lo que dejó [`resolve`] además de los papeles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resolved {
    pub outline: Outline,
    /// Los índices (en los bloques de antes) que pasaron a `meta` como título o subtítulo y
    /// salieron de la lista, de menor a mayor: quien guarda índices de bloques los corre.
    pub moved: Vec<usize>,
}

/// Corre las reglas sobre los encabezados de `blocks` y les escribe su papel: un título o un
/// subtítulo pasa a `meta` (y sale de los bloques), un encabezado recibe su nivel y lo que no
/// es estructura queda como párrafo.
pub fn resolve(blocks: &mut Vec<Block>, meta: &mut Meta, declared: &Declarations, rules: &Rules) -> Resolved {
    let mut outline = Outline { candidates: candidates(blocks, declared), classes: Vec::new() };
    rules.run(&mut outline);
    let below = outline.declared_depth().min(MAX_LEVEL - 1) as usize;
    for (i, class) in outline.classes.iter().enumerate() {
        let level = (below + i + 1).min(MAX_LEVEL as usize) as u8;
        for &m in &class.members {
            outline.candidates[m].role.get_or_insert(Role::Heading(level));
        }
    }
    let mut moved = Vec::new();
    for c in &outline.candidates {
        let t = match &blocks[c.block] {
            Block::Heading(h) => h.body.clone(),
            Block::Paragraph(t) => t.clone(),
            _ => unreachable!("los candidatos salen de párrafos y encabezados"),
        };
        match c.role {
            Some(Role::Title) => {
                append(&mut meta.title, t);
                moved.push(c.block);
            }
            Some(Role::Subtitle) => {
                append(&mut meta.subtitle, t);
                moved.push(c.block);
            }
            Some(Role::Heading(l)) => blocks[c.block] = Block::Heading(Heading { level: l.clamp(1, MAX_LEVEL), body: t }),
            // Lo que no es estructura, y un encabezado cuyo nivel ninguna regla decidió (si se
            // apagaron las reglas de tamaño), queda como párrafo.
            Some(Role::Body) | None => blocks[c.block] = Block::Paragraph(t),
        }
    }
    moved.sort_unstable();
    for &i in moved.iter().rev() {
        blocks.remove(i);
    }
    Resolved { outline, moved }
}

/// Suma un texto al título o al subtítulo: varios bloques de portada van en líneas
/// separadas.
fn append(slot: &mut Option<Text>, t: TextBlock) {
    match slot {
        None => *slot = Some(Text { text: t.text, runs: t.runs, source: t.source }),
        Some(prev) => {
            let format = prev.runs.last().map(|r| r.format.clone()).or_else(|| t.runs.first().map(|r| r.format.clone())).unwrap_or_default();
            prev.text.push('\n');
            prev.text.push_str(&t.text);
            prev.runs.push(Run::new(1, format));
            prev.runs.extend(t.runs);
            prev.runs = merge_runs(std::mem::take(&mut prev.runs));
            prev.source.regions.extend(t.source.regions);
        }
    }
}

/// El esquema del estado de las reglas, tal como se versiona en `schema/outline.schema.json`.
pub fn schema() -> String {
    serde_json::to_string_pretty(&schemars::schema_for!(Outline)).expect("un esquema siempre serializa") + "
"
}

/// Un índice de bloque de antes de [`resolve`], en la lista de después.
pub fn shift(index: usize, moved: &[usize]) -> usize {
    index - moved.iter().filter(|&&m| m < index).count()
}

/// Un marcador más largo que esto es una frase, no un título.
const TOC_MAX_WORDS: usize = 20;

/// Marca como declarados los bloques que nombra la jerarquía del documento: cada entrada con
/// destino busca, en esa superficie, el primer bloque de texto con el mismo texto (sin
/// mayúsculas, espacios de más ni puntuación final) o que empiece con él, y lo vuelve un
/// encabezado de ese nivel. Una entrada sin destino lo busca en todo el documento. Devuelve
/// cuántas entradas encontraron su bloque.
///
/// No todo lo declarado es jerarquía: hay PDFs con un marcador por párrafo o por nota al pie,
/// y otros con los nombres de los archivos que se unieron. Una entrada con forma de frase
/// (más de `TOC_MAX_WORDS` palabras, o que termina en punto) no se declara, y un nombre de
/// archivo no coincide con ningún bloque.
pub fn declare(blocks: &mut [Block], toc: &ir::Toc) -> usize {
    let key = |t: &str| {
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        t.trim_end_matches(|c: char| c.is_ascii_punctuation()).to_string()
    };
    let mut taken = vec![false; blocks.len()];
    let mut found = 0;
    for e in &toc.entries {
        let want = key(&e.title);
        let sentence = e.title.split_whitespace().count() > TOC_MAX_WORDS || e.title.trim_end().ends_with('.');
        if want.is_empty() || sentence {
            continue;
        }
        let surface = e.target.as_ref().and_then(Region::surface);
        let hit = blocks.iter().enumerate().position(|(i, b)| {
            let Some(t) = b.text_block() else { return false };
            let on = surface.is_none_or(|s| t.source.regions.iter().any(|r| r.surface() == Some(s)));
            let have = key(&t.text);
            !taken[i] && on && (have == want || have.starts_with(&want))
        });
        if let Some(i) = hit {
            taken[i] = true;
            found += 1;
            let t = blocks[i].text_block().cloned().expect("se eligió un bloque de texto");
            blocks[i] = Block::Heading(Heading { level: e.level.max(1), body: t });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Como los contratos de `ir`: `UPDATE_SCHEMAS=1 cargo test -p outline` lo reescribe.
    #[test]
    fn versioned_schema_matches_the_types() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/outline.schema.json");
        if std::env::var_os("UPDATE_SCHEMAS").is_some() {
            std::fs::write(&path, schema()).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        assert!(have == schema(), "outline.schema.json no coincide con los tipos: correr `UPDATE_SCHEMAS=1 cargo test -p outline` y revisar el cambio");
    }
}

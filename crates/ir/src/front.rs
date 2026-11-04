//! Frontend: el contrato público del engine. Un documento entero en orden de lectura, sin
//! páginas, con la forma del AST de Pandoc (`pandoc-types` 1.23) más lo que Pandoc descarta:
//! apariencia, procedencia, confianza y valores tipados.
//!
//! Es estructura visual resuelta, sin significado: una fila está en negrita y tiene una raya
//! arriba, no "es un total". De dónde salió cada bloque queda como procedencia (`source`);
//! quien consume el documento no debería necesitarla.
//!
//! Un adaptador cuya tecnología ya resuelve estructura (un docx) lo produce directo; si solo
//! hay geometría (un PDF), un reconstructor lo levanta desde el `Back`.
//!
//! **Una sola forma.** Las listas están siempre (vacías si no hay nada) y los tramos también:
//! un texto con un solo formato tiene un solo tramo. Lo que puede no existir (un vínculo, un
//! resaltado, un título) se omite, pero nunca cambia la forma de lo que lo contiene.
//!
//! **Lo derivado.** Varios campos son redundantes a propósito, para que quien lee no tenga que
//! calcularlos, y siempre se derivan en un solo sentido: el formato resuelto de un tramo sale
//! de su estilo más lo que el autor cambió a mano, el `text` de una celda sale de sus bloques
//! y su `col`, de los spans. [`Document::check`] verifica que se cumpla.
//!
//! **Tokens.** Cada celda guarda el texto tal como se lee y, si su forma lo permite, el valor
//! parseado (número, fecha, porcentaje). El texto nunca se descarta.
//!
//! **Evolución.** `front_version` es `[mayor, menor]`: un campo opcional nuevo sube la menor,
//! y cambiar el significado de uno, la mayor.

use crate::{BBox, Hash, Reason};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// v1: encabezados, párrafos, tablas con grilla y figuras, por página.
/// v2: documento entero; procedencia por regiones de superficie; huecos como bloques.
/// v3: título y subtítulo fuera de la jerarquía; a lo sumo `MAX_LEVEL` niveles.
/// v4: la forma de Pandoc. Tramos con formato completo, hoja de estilos, formato de párrafo,
///     secciones, listas, notas, tablas de grilla implícita y metadatos aparte.
pub const FRONT_VERSION: [u32; 2] = [4, 0];

/// Niveles de encabezado, como `h1`–`h6` en HTML o los estilos de título de Google Docs.
pub const MAX_LEVEL: u8 = 6;

/// Lo que entrega el engine por cada documento.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Document {
    /// `[mayor, menor]`, como `pandoc-api-version`.
    pub front_version: [u32; 2],
    /// El blob del que salió.
    pub origin: Hash,
    /// El `Back` del que se reconstruyó, si hubo uno: las regiones de `source` apuntan a sus
    /// superficies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<Hash>,
    pub meta: Meta,
    /// La hoja de estilos: declarada por el formato (un docx) o inferida (un PDF). Cada bloque
    /// de texto, tramo con estilo de carácter y tabla nombra uno por su `id`.
    pub styles: Vec<Style>,
    /// Tramos de bloques que comparten la misma hoja. Vacío si el formato no tiene hojas.
    pub sections: Vec<Section>,
    /// En orden de lectura del documento.
    pub blocks: Vec<Block>,
    /// Notas al pie y al final, llamadas desde el texto por un tramo con `note`.
    pub notes: Vec<Note>,
}

/// Lo que el documento dice de sí mismo. Título y subtítulo salen solo del tramo inicial (la
/// portada); más abajo, un texto con estilo de título es un párrafo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Meta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Text>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<Text>,
    pub authors: Vec<String>,
    /// Tal como la declara el documento; ISO 8601 si se pudo leer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub keywords: Vec<String>,
}

/// Un texto suelto con sus tramos, fuera de un bloque (el título en `meta`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Text {
    pub text: String,
    pub runs: Vec<Run>,
    pub source: Source,
}

/// `#RRGGBB`, en mayúsculas.
pub type Color = String;

/// El formato de un carácter, ya resuelto. Lo que nunca falta en un texto real (familia,
/// tamaño y color) está siempre; los interruptores se omiten cuando están apagados.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CharFormat {
    /// La familia, sin prefijo de subconjunto ni sufijos de estilo (`Arial`, no
    /// `ABCDEF+Arial-BoldMT`).
    pub font: String,
    /// En puntos.
    pub size: f32,
    #[schemars(regex(pattern = r"^#[0-9A-F]{6}$"))]
    pub color: Color,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub strike: bool,
    #[serde(default, skip_serializing_if = "Script::is_normal")]
    pub script: Script,
    #[serde(default, skip_serializing_if = "Caps::is_normal")]
    pub caps: Caps,
    /// Color de fondo del texto, si tiene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^#[0-9A-F]{6}$"))]
    pub highlight: Option<Color>,
}

impl Default for CharFormat {
    fn default() -> Self {
        CharFormat {
            font: "Times New Roman".into(),
            size: 10.0,
            color: "#000000".into(),
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            script: Script::Normal,
            caps: Caps::Normal,
            highlight: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Script {
    #[default]
    Normal,
    Super,
    Sub,
}

impl Script {
    fn is_normal(&self) -> bool {
        *self == Script::Normal
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Caps {
    #[default]
    Normal,
    Small,
    All,
}

impl Caps {
    fn is_normal(&self) -> bool {
        *self == Caps::Normal
    }
}

/// Un tramo del texto: los tramos se reparten el texto en orden, sin superponerse.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// Largo en caracteres Unicode (lo que cuenta `chars()` en Rust; en JavaScript,
    /// `[...text].length`).
    pub len: u32,
    #[serde(flatten)]
    pub format: CharFormat,
    /// El estilo de carácter, si el tramo usa uno.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// URL de destino.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// El `id` de una nota de `Document::notes`: el tramo es su llamada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// En [0, 1], si salió de un modelo (OCR).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

impl Run {
    pub fn new(len: usize, format: CharFormat) -> Self {
        Run { len: len as u32, format, style: None, link: None, note: None, confidence: None }
    }

    /// Mismo formato y atributos: dos tramos así seguidos son uno.
    pub fn same_as(&self, o: &Run) -> bool {
        self.format == o.format && self.style == o.style && self.link == o.link && self.note == o.note && self.confidence == o.confidence
    }
}

/// Junta los tramos vecinos iguales y descarta los vacíos.
pub fn merge_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for r in runs.into_iter().filter(|r| r.len > 0) {
        match out.last_mut() {
            Some(last) if last.same_as(&r) => last.len += r.len,
            _ => out.push(r),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Indent {
    /// En puntos, desde el margen.
    pub left: f32,
    pub right: f32,
    /// Sangría de la primera línea respecto de las demás; negativa si es francesa.
    pub first_line: f32,
}

/// El formato de un párrafo, ya resuelto.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParagraphFormat {
    pub align: Align,
    pub indent: Indent,
    /// En puntos.
    pub space_before: f32,
    pub space_after: f32,
    /// Distancia entre líneas como múltiplo del tamaño de la letra.
    pub line_height: f32,
}

impl Default for ParagraphFormat {
    fn default() -> Self {
        ParagraphFormat { align: Align::Left, indent: Indent::default(), space_before: 0.0, space_after: 0.0, line_height: 1.15 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StyleKind {
    Paragraph,
    Character,
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StyleOrigin {
    /// El formato lo trae (`styles.xml` de un docx).
    Declared,
    /// Lo armó el reconstructor agrupando textos que se ven igual (un PDF).
    Inferred,
}

/// Un estilo de la hoja, con su formato ya resuelto: la herencia está aplicada, y `based_on`
/// queda como procedencia.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Style {
    pub id: String,
    pub name: String,
    pub kind: StyleKind,
    /// El estilo del que hereda; el raíz no tiene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    pub origin: StyleOrigin,
    pub format: ParagraphFormat,
    pub char: CharFormat,
}

/// Un tramo de bloques consecutivos con la misma hoja, desde `blocks[from]` hasta el `from`
/// de la siguiente sección.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Section {
    pub from: u32,
    pub page: PageSize,
    pub margins: Margins,
    /// Columnas de texto.
    #[schemars(range(min = 1))]
    pub columns: u8,
    pub headers: Vec<Furniture>,
    pub footers: Vec<Furniture>,
}

/// En puntos; la orientación es la que resulta de comparar los dos.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Margins {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// Un encabezado o pie de página.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Furniture {
    pub on: FurnitureOn,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FurnitureOn {
    All,
    First,
    Even,
}

/// La jerarquía que declara el documento (los marcadores de un PDF, el `nav` de un EPUB),
/// de un adaptador que la tiene pero no entrega el frontend completo. El host la empareja
/// con los encabezados del documento reconstruido.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Toc {
    /// En el orden del documento.
    pub entries: Vec<TocEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TocEntry {
    /// Tal como lo declara el documento.
    pub title: String,
    /// 1 es el primer nivel. Puede pasar de `MAX_LEVEL`: el que arma la jerarquía lo acota.
    pub level: u8,
    /// A dónde lleva, si se sabe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Region>,
}

/// El layout de una sola superficie, antes de componer el documento. Es un paso interno del
/// reconstructor: no sale del engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PageLayout {
    pub width: f32,
    pub height: f32,
    /// Columnas de texto de la hoja.
    pub columns: u8,
    /// En orden de lectura dentro de la hoja. Los encabezados todavía no tienen nivel (0).
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Paragraph(TextBlock),
    /// Un encabezado de la jerarquía del documento.
    Heading(Heading),
    List(List),
    Table(Table),
    Figure(Figure),
    /// Una raya horizontal que separa el texto.
    Rule { source: Source },
    /// Contenido que no se pudo resolver, en el lugar del orden de lectura donde estaría
    /// (por ejemplo, una página en cuarentena). El documento sigue entero alrededor.
    Gap { reason: Reason, source: Source },
}

impl Block {
    pub fn source(&self) -> &Source {
        match self {
            Block::Paragraph(t) => &t.source,
            Block::Heading(h) => &h.body.source,
            Block::List(l) => &l.source,
            Block::Table(t) => &t.source,
            Block::Figure(f) => &f.source,
            Block::Rule { source } | Block::Gap { source, .. } => source,
        }
    }

    /// El texto de un párrafo o un encabezado.
    pub fn text_block(&self) -> Option<&TextBlock> {
        match self {
            Block::Paragraph(t) => Some(t),
            Block::Heading(h) => Some(&h.body),
            _ => None,
        }
    }

    pub fn text_block_mut(&mut self) -> Option<&mut TextBlock> {
        match self {
            Block::Paragraph(t) => Some(t),
            Block::Heading(h) => Some(&mut h.body),
            _ => None,
        }
    }

    /// Todo el texto que contiene, en orden, con un espacio entre bloques.
    pub fn plain_text(&self) -> String {
        match self {
            Block::Paragraph(t) => t.text.clone(),
            Block::Heading(h) => h.body.text.clone(),
            Block::List(l) => l.items.iter().map(|i| plain(i)).collect::<Vec<_>>().join(" "),
            Block::Table(t) => t.head.iter().chain(&t.rows).chain(&t.foot).flat_map(|r| r.cells.iter().map(|c| c.text.as_str())).collect::<Vec<_>>().join(" "),
            Block::Figure(f) => plain(&f.caption),
            Block::Rule { .. } | Block::Gap { .. } => String::new(),
        }
    }
}

/// Visita cada texto de los bloques, a cualquier profundidad (ítems, celdas, leyendas).
pub fn each_text_mut(blocks: &mut [Block], f: &mut dyn FnMut(&mut TextBlock)) {
    for b in blocks {
        match b {
            Block::Paragraph(t) => f(t),
            Block::Heading(h) => f(&mut h.body),
            Block::List(l) => l.items.iter_mut().for_each(|i| each_text_mut(i, f)),
            Block::Table(t) => {
                for r in t.head.iter_mut().chain(t.rows.iter_mut()).chain(t.foot.iter_mut()) {
                    for c in &mut r.cells {
                        each_text_mut(&mut c.blocks, f);
                    }
                }
                each_text_mut(&mut t.caption, f);
            }
            Block::Figure(fig) => each_text_mut(&mut fig.caption, f),
            Block::Rule { .. } | Block::Gap { .. } => {}
        }
    }
}

/// El texto corrido de una lista de bloques, con un espacio entre bloques.
pub fn plain(blocks: &[Block]) -> String {
    blocks.iter().map(Block::plain_text).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Un párrafo, o el texto de un encabezado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextBlock {
    /// Las líneas que solo corta el ancho de la hoja se unen con un espacio; un salto de línea
    /// del autor es un `\n`.
    pub text: String,
    /// Cubren el texto entero; hay al menos uno si hay texto.
    pub runs: Vec<Run>,
    /// El `id` de su estilo de párrafo.
    pub style: String,
    pub format: ParagraphFormat,
    /// Grados en sentido horario, si el texto no es horizontal (sellos, márgenes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f32>,
    /// La menor confianza entre sus tramos, si alguno salió de un modelo (OCR).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    pub source: Source,
}

impl TextBlock {
    /// Un texto con un solo formato.
    pub fn plain(text: impl Into<String>, style: impl Into<String>, format: ParagraphFormat, char: CharFormat, source: Source) -> Self {
        let text = text.into();
        let runs = if text.is_empty() { vec![] } else { vec![Run::new(text.chars().count(), char)] };
        TextBlock { text, runs, style: style.into(), format, angle: None, confidence: None, source }
    }

    /// El formato de carácter que más texto ocupa.
    pub fn dominant(&self) -> Option<&CharFormat> {
        dominant(&self.text, &self.runs)
    }
}

/// El formato de los tramos que más caracteres visibles cubren; a igual cantidad, el
/// primero.
pub fn dominant<'a>(text: &str, runs: &'a [Run]) -> Option<&'a CharFormat> {
    let chars: Vec<char> = text.chars().collect();
    let mut best: Vec<(&CharFormat, usize)> = Vec::new();
    let mut at = 0;
    for r in runs {
        let end = (at + r.len as usize).min(chars.len());
        let inked = chars[at.min(end)..end].iter().filter(|c| !c.is_whitespace()).count();
        at = end;
        match best.iter_mut().find(|(f, _)| *f == &r.format) {
            Some((_, n)) => *n += inked,
            None => best.push((&r.format, inked)),
        }
    }
    best.iter().max_by(|a, b| a.1.cmp(&b.1).then(std::cmp::Ordering::Greater)).map(|(f, _)| *f)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Heading {
    /// De 1 a `MAX_LEVEL`: la posición en la estructura del documento (1 es una sección, 2
    /// una subsección), no el tamaño de la letra.
    #[schemars(range(min = 1, max = 6))]
    pub level: u8,
    #[serde(flatten)]
    pub body: TextBlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Numbering {
    Bullet,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

/// Lo que rodea al número: `1.`, `1)`, `(1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Delimiter {
    /// Viñetas, o un número sin nada alrededor.
    None,
    Period,
    Paren,
    Parens,
}

/// Una lista: cada ítem es una lista de bloques, que puede tener otra lista adentro.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct List {
    /// Si `numbering` no es `bullet`.
    pub ordered: bool,
    /// El número del primer ítem (1 en una lista de viñetas).
    pub start: u32,
    pub numbering: Numbering,
    pub delimiter: Delimiter,
    pub items: Vec<Vec<Block>>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Figure {
    /// La imagen en el store, si se extrajo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Hash>,
    pub caption: Vec<Block>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Table {
    /// El `id` de su estilo de tabla.
    pub style: String,
    pub columns: Vec<Column>,
    /// Columnas de etiquetas a la izquierda (las que nombran cada fila).
    pub label_columns: u32,
    pub head: Vec<Row>,
    pub rows: Vec<Row>,
    pub foot: Vec<Row>,
    pub caption: Vec<Block>,
    /// Rayas debajo de la última fila (2 = doble raya).
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub rules_below: u8,
    pub source: Source,
}

impl Table {
    /// Todas las filas, de arriba hacia abajo.
    pub fn all_rows(&self) -> impl Iterator<Item = &Row> {
        self.head.iter().chain(&self.rows).chain(&self.foot)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Column {
    pub align: Align,
    /// Fracción del ancho de la tabla, como el `ColWidth` de Pandoc.
    pub width: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Row {
    pub format: RowFormat,
    /// Solo las celdas que existen, de izquierda a derecha; lo que cubre una celda combinada
    /// de una fila de arriba no aparece, y una posición sin celda es una celda vacía.
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RowFormat {
    /// La etiqueta entera está en negrita.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    /// Nivel de sangría de la etiqueta dentro de la tabla (0 = el más a la izquierda).
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub indent: u8,
    /// Rayas que separan esta fila de la anterior (2 = doble raya). Una raya es un separador
    /// entre filas: el PDF no dice a cuál de las dos pertenece.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub rules_above: u8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

/// Una celda de la grilla.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cell {
    /// La columna donde empieza, derivada de los spans de la fila y de las de arriba.
    pub col: u32,
    #[schemars(range(min = 1))]
    pub row_span: u32,
    #[schemars(range(min = 1))]
    pub col_span: u32,
    pub align: Align,
    pub valign: VAlign,
    /// Color de fondo, si tiene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^#[0-9A-F]{6}$"))]
    pub fill: Option<Color>,
    /// El texto corrido de sus bloques.
    pub text: String,
    /// El valor, si la forma del texto lo permite.
    #[serde(default, flatten, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// La menor de sus tramos, si alguno salió de un modelo (OCR).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    /// Su contenido: casi siempre un solo párrafo.
    pub blocks: Vec<Block>,
}

impl Cell {
    /// Una celda de una columna y una fila con estos bloques; `text`, `value` y `confidence`
    /// salen de ellos.
    pub fn new(col: u32, align: Align, blocks: Vec<Block>) -> Self {
        let text = plain(&blocks);
        let confidence = blocks.iter().filter_map(|b| b.text_block()?.confidence).reduce(f32::min);
        Cell { col, row_span: 1, col_span: 1, align, valign: VAlign::Top, fill: None, value: crate::token::value(&text), text, confidence, blocks }
    }
}

/// Valor de un token según su forma. Los números son decimales exactos en texto canónico
/// (`-582217367`, `1234.5`): ni separadores de miles ni coma decimal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    Num(String),
    /// Un número precedido por un símbolo o código de moneda (`$ 1.234`, `US$ 10`). La
    /// moneda va tal como aparece: qué significa `$` lo decide quien interpreta.
    Money { num: String, currency: String },
    /// El número de un porcentaje: `12,5%` → `12.5`.
    Percent(String),
    /// ISO 8601 (`2026-06-30`).
    Date(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotePlace {
    Foot,
    End,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Note {
    pub id: String,
    pub place: NotePlace,
    pub blocks: Vec<Block>,
    pub source: Source,
}

/// De dónde salió el bloque: procedencia, no interfaz. Puede ser más de una región, por
/// ejemplo una tabla que sigue en la hoja siguiente.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Source {
    pub regions: Vec<Region>,
}

impl Source {
    /// Una sola caja en una superficie.
    pub fn on(surface: u32, bbox: BBox) -> Self {
        Source { regions: vec![Region::Surface { surface, bbox: Some(bbox) }] }
    }

    /// La superficie entera, cuando no hay una caja que señalar (una página en cuarentena).
    pub fn whole(surface: u32) -> Self {
        Source { regions: vec![Region::Surface { surface, bbox: None }] }
    }

    /// Un elemento del cuerpo de un documento con estructura propia.
    pub fn element(index: u32) -> Self {
        Source { regions: vec![Region::Element { index }] }
    }

    /// La caja que envuelve sus regiones con caja en `surface`, si tiene alguna ahí.
    pub fn bbox_on(&self, surface: u32) -> Option<BBox> {
        self.regions
            .iter()
            .filter_map(|r| match r {
                Region::Surface { surface: s, bbox } if *s == surface => *bbox,
                _ => None,
            })
            .reduce(BBox::union)
    }

    /// La primera superficie de donde sale, si sale de una.
    pub fn first_surface(&self) -> Option<u32> {
        self.regions.iter().filter_map(Region::surface).min()
    }
}

/// Una parte del origen. Cada tecnología agrega la suya (un párrafo de docx, un rango de una
/// hoja de cálculo) como variante nueva.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Region {
    /// Una caja en una superficie del backend (`Back::surfaces[surface]`), en sus coordenadas;
    /// sin caja, la superficie entera.
    Surface {
        surface: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bbox: Option<BBox>,
    },
    /// Un elemento del cuerpo de un documento con estructura propia (un párrafo o una tabla de
    /// un docx), por su posición entre los elementos del cuerpo.
    Element { index: u32 },
}

impl Region {
    /// La superficie, si la región está en una.
    pub fn surface(&self) -> Option<u32> {
        match self {
            Region::Surface { surface, .. } => Some(*surface),
            Region::Element { .. } => None,
        }
    }
}

impl Document {
    /// Un documento vacío del blob `origin`.
    pub fn new(origin: Hash, back: Option<Hash>) -> Self {
        Document { front_version: FRONT_VERSION, origin, back, meta: Meta::default(), styles: vec![], sections: vec![], blocks: vec![], notes: vec![] }
    }

    /// Visita cada texto del documento: el cuerpo, los encabezados y pies, y las notas.
    pub fn each_text_mut(&mut self, f: &mut dyn FnMut(&mut TextBlock)) {
        each_text_mut(&mut self.blocks, f);
        for s in &mut self.sections {
            for x in s.headers.iter_mut().chain(s.footers.iter_mut()) {
                each_text_mut(&mut x.blocks, f);
            }
        }
        for n in &mut self.notes {
            each_text_mut(&mut n.blocks, f);
        }
    }

    /// Las reglas que el esquema no puede expresar: los tramos cubren su texto, cada celda
    /// dice bien su columna, los estilos y las notas que se nombran existen, las secciones
    /// van en orden. Devuelve lo que no se cumple.
    pub fn check(&self) -> Vec<String> {
        let mut errs = Vec::new();
        let styles: HashSet<&str> = self.styles.iter().map(|s| s.id.as_str()).collect();
        let notes: HashSet<&str> = self.notes.iter().map(|n| n.id.as_str()).collect();
        if styles.len() != self.styles.len() {
            errs.push("estilos con el mismo id".into());
        }
        for s in &self.styles {
            if let Some(b) = &s.based_on
                && !styles.contains(b.as_str())
            {
                errs.push(format!("el estilo {} hereda de {b}, que no existe", s.id));
            }
        }
        let mut c = Checker { styles: &styles, notes: &notes, errs: &mut errs };
        if let Some(t) = &self.meta.title {
            c.runs("meta.title", &t.text, &t.runs);
        }
        if let Some(t) = &self.meta.subtitle {
            c.runs("meta.subtitle", &t.text, &t.runs);
        }
        c.blocks("blocks", &self.blocks);
        for n in &self.notes {
            c.blocks(&format!("notes.{}", n.id), &n.blocks);
        }
        let mut prev = None;
        for (i, s) in self.sections.iter().enumerate() {
            if prev.is_some_and(|p| s.from <= p) || (s.from as usize > self.blocks.len()) || (i == 0 && s.from != 0) {
                errs.push(format!("sections[{i}].from = {} fuera de orden", s.from));
            }
            prev = Some(s.from);
            for f in s.headers.iter().chain(&s.footers) {
                let mut c = Checker { styles: &styles, notes: &notes, errs: &mut errs };
                c.blocks(&format!("sections[{i}]"), &f.blocks);
            }
        }
        errs
    }
}

struct Checker<'a> {
    styles: &'a HashSet<&'a str>,
    notes: &'a HashSet<&'a str>,
    errs: &'a mut Vec<String>,
}

impl Checker<'_> {
    fn runs(&mut self, at: &str, text: &str, runs: &[Run]) {
        let n = text.chars().count();
        let sum: usize = runs.iter().map(|r| r.len as usize).sum();
        if sum != n {
            self.errs.push(format!("{at}: los tramos suman {sum} y el texto tiene {n}"));
        }
        for r in runs {
            if let Some(s) = &r.style
                && !self.styles.contains(s.as_str())
            {
                self.errs.push(format!("{at}: estilo de carácter {s} inexistente"));
            }
            if let Some(id) = &r.note
                && !self.notes.contains(id.as_str())
            {
                self.errs.push(format!("{at}: nota {id} inexistente"));
            }
        }
    }

    fn text(&mut self, at: &str, t: &TextBlock) {
        self.runs(at, &t.text, &t.runs);
        if !self.styles.is_empty() && !self.styles.contains(t.style.as_str()) {
            self.errs.push(format!("{at}: estilo {} inexistente", t.style));
        }
    }

    fn blocks(&mut self, at: &str, blocks: &[Block]) {
        for (i, b) in blocks.iter().enumerate() {
            let at = format!("{at}[{i}]");
            match b {
                Block::Paragraph(t) => self.text(&at, t),
                Block::Heading(h) => {
                    if !(1..=MAX_LEVEL).contains(&h.level) {
                        self.errs.push(format!("{at}: nivel {}", h.level));
                    }
                    self.text(&at, &h.body);
                }
                Block::List(l) => {
                    if l.ordered == (l.numbering == Numbering::Bullet) {
                        self.errs.push(format!("{at}: ordered no coincide con numbering"));
                    }
                    for (k, item) in l.items.iter().enumerate() {
                        self.blocks(&format!("{at}.items[{k}]"), item);
                    }
                }
                Block::Table(t) => self.table(&at, t),
                Block::Figure(f) => self.blocks(&format!("{at}.caption"), &f.caption),
                Block::Rule { .. } | Block::Gap { .. } => {}
            }
        }
    }

    fn table(&mut self, at: &str, t: &Table) {
        if !self.styles.is_empty() && !self.styles.contains(t.style.as_str()) {
            self.errs.push(format!("{at}: estilo de tabla {} inexistente", t.style));
        }
        let ncols = t.columns.len() as u32;
        // Lo que cubren las celdas de filas de arriba con `row_span`: (columna, filas que faltan).
        let mut pending: Vec<u32> = vec![0; ncols as usize];
        for (r, row) in t.all_rows().enumerate() {
            // Una posición sin celda es una celda vacía; lo que no puede pasar es que una celda
            // empiece antes que la anterior termine o sobre lo que cubre una de arriba.
            let mut col = 0;
            for (k, cell) in row.cells.iter().enumerate() {
                let covered = (cell.col..(cell.col + cell.col_span).min(ncols)).any(|c| pending[c as usize] > 0);
                if cell.col < col || covered {
                    self.errs.push(format!("{at}.rows[{r}].cells[{k}]: col {} se superpone con otra celda", cell.col));
                }
                if cell.col + cell.col_span > ncols || cell.row_span == 0 || cell.col_span == 0 {
                    self.errs.push(format!("{at}.rows[{r}].cells[{k}]: se sale de la grilla"));
                    break;
                }
                for c in cell.col..cell.col + cell.col_span {
                    pending[c as usize] = cell.row_span;
                }
                if cell.text != plain(&cell.blocks) {
                    self.errs.push(format!("{at}.rows[{r}].cells[{k}]: text no sale de sus bloques"));
                }
                self.blocks(&format!("{at}.rows[{r}].cells[{k}]"), &cell.blocks);
                col = cell.col + cell.col_span;
            }
            for p in pending.iter_mut() {
                *p = p.saturating_sub(1);
            }
        }
        self.blocks(&format!("{at}.caption"), &t.caption);
    }
}

/// Pone el `col` de cada celda a partir de los spans: lo que un adaptador llama después de
/// armar las filas.
pub fn assign_columns(rows: &mut [&mut Row], ncols: u32) {
    let mut pending: Vec<u32> = vec![0; ncols as usize];
    for row in rows.iter_mut() {
        let mut col = 0;
        for cell in row.cells.iter_mut() {
            while col < ncols && pending[col as usize] > 0 {
                col += 1;
            }
            cell.col = col;
            for c in col..(col + cell.col_span).min(ncols) {
                pending[c as usize] = cell.row_span;
            }
            col += cell.col_span;
        }
        for p in pending.iter_mut() {
            *p = p.saturating_sub(1);
        }
    }
}

/// `[r, g, b]` → `#RRGGBB`.
pub fn hex(rgb: [u8; 3]) -> Color {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bbox(x0: f32, y0: f32, x1: f32, y1: f32) -> BBox {
        BBox { x0, y0, x1, y1 }
    }

    fn para(text: &str) -> Block {
        Block::Paragraph(TextBlock::plain(text, "cuerpo", ParagraphFormat::default(), CharFormat::default(), Source::element(0)))
    }

    fn cell(col: u32, text: &str) -> Cell {
        Cell::new(col, Align::Right, vec![para(text)])
    }

    #[test]
    fn cell_serializes_flat_with_its_value() {
        let c = cell(1, "(582.217.367)");
        let json = serde_json::to_value(&c).unwrap();
        assert_eq!(json["num"], "-582217367");
        assert_eq!(json["col"], 1);
        assert_eq!(json["text"], "(582.217.367)");
        assert!(json.get("fill").is_none());
        assert_eq!(serde_json::from_value::<Cell>(json).unwrap(), c);
    }

    #[test]
    fn run_flattens_its_format_and_omits_what_is_off() {
        let r = Run { link: Some("https://cnv.gov.ar".into()), ..Run::new(5, CharFormat { bold: true, ..Default::default() }) };
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(json, r##"{"len":5,"font":"Times New Roman","size":10.0,"color":"#000000","bold":true,"link":"https://cnv.gov.ar"}"##);
        assert_eq!(serde_json::from_str::<Run>(&json).unwrap(), r);
    }

    #[test]
    fn neighbour_runs_with_the_same_format_merge() {
        let f = CharFormat::default();
        let b = CharFormat { bold: true, ..Default::default() };
        let runs = merge_runs(vec![Run::new(3, f.clone()), Run::new(1, f.clone()), Run::new(0, b.clone()), Run::new(2, b)]);
        assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), [4, 2]);
    }

    #[test]
    fn heading_flattens_its_text() {
        let b = Block::Heading(Heading { level: 2, body: TextBlock::plain("Nota 1", "h2", ParagraphFormat::default(), CharFormat::default(), Source::element(3)) });
        let json = serde_json::to_value(&b).unwrap();
        assert_eq!((json["kind"].as_str(), json["level"].as_u64(), json["text"].as_str()), (Some("heading"), Some(2), Some("Nota 1")));
        assert_eq!(serde_json::from_value::<Block>(json).unwrap(), b);
    }

    #[test]
    fn source_is_a_list_of_tagged_regions() {
        let s = Source::on(3, bbox(1.0, 2.0, 3.0, 4.0));
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, r#"[{"kind":"surface","surface":3,"bbox":{"x0":1.0,"y0":2.0,"x1":3.0,"y1":4.0}}]"#);
        assert_eq!(serde_json::from_str::<Source>(&json).unwrap(), s);
    }

    #[test]
    fn table_across_two_surfaces_is_one_block() {
        let mut source = Source::on(4, bbox(50.0, 600.0, 550.0, 780.0));
        source.regions.push(Region::Surface { surface: 5, bbox: Some(bbox(50.0, 40.0, 550.0, 200.0)) });
        source.regions.push(Region::Surface { surface: 5, bbox: Some(bbox(50.0, 200.0, 550.0, 260.0)) });
        assert_eq!(source.bbox_on(5), Some(bbox(50.0, 40.0, 550.0, 260.0)));
        assert_eq!(source.bbox_on(6), None);
    }

    fn table(rows: Vec<Row>) -> Table {
        let column = Column { align: Align::Right, width: 1.0 / 3.0 };
        Table { style: "cuerpo".into(), columns: vec![column; 3], label_columns: 1, head: vec![], rows, foot: vec![], caption: vec![], rules_below: 0, source: Source::element(0) }
    }

    #[test]
    fn columns_follow_spans_from_rows_above() {
        let caja = Cell { row_span: 2, ..cell(0, "Caja") };
        let mut rows = vec![Row { format: RowFormat::default(), cells: vec![caja, cell(0, "1"), cell(0, "2")] }, Row { format: RowFormat::default(), cells: vec![cell(0, "3"), cell(0, "4")] }];
        assign_columns(&mut rows.iter_mut().collect::<Vec<_>>(), 3);
        assert_eq!(rows[1].cells.iter().map(|c| c.col).collect::<Vec<_>>(), [1, 2], "la columna 0 la cubre Caja");
        let mut d = Document::new(Hash::of(b"x"), None);
        d.blocks.push(Block::Table(table(rows)));
        assert_eq!(d.check(), Vec::<String>::new());
        // Una columna mal puesta se detecta.
        if let Block::Table(t) = &mut d.blocks[0] {
            t.rows[1].cells[0].col = 0;
        }
        assert_eq!(d.check().len(), 1, "{:?}", d.check());
    }

    #[test]
    fn check_catches_runs_that_do_not_cover_the_text() {
        let mut d = Document::new(Hash::of(b"x"), None);
        let mut t = TextBlock::plain("Hola", "cuerpo", ParagraphFormat::default(), CharFormat::default(), Source::element(0));
        t.runs[0].len = 3;
        d.blocks.push(Block::Paragraph(t));
        assert_eq!(d.check(), ["blocks[0]: los tramos suman 3 y el texto tiene 4"]);
    }

    #[test]
    fn dominant_format_counts_visible_characters() {
        let b = CharFormat { bold: true, ..Default::default() };
        let t = TextBlock { runs: vec![Run::new(3, b.clone()), Run::new(8, CharFormat::default())], ..TextBlock::plain("Ab cdefghij", "x", ParagraphFormat::default(), CharFormat::default(), Source::element(0)) };
        assert_eq!(t.dominant(), Some(&CharFormat::default()));
    }

    #[test]
    fn document_round_trips_with_a_gap() {
        let mut d = Document::new(Hash::of(b"pdf"), Some(Hash::of(b"back")));
        d.blocks = vec![para("Estados contables"), Block::Gap { reason: Reason::PageCorrupt, source: Source::whole(1) }];
        let json = serde_json::to_string(&d).unwrap();
        assert!(json.contains(r#"{"kind":"gap","reason":"page_corrupt","source":[{"kind":"surface","surface":1}]}"#), "{json}");
        assert!(json.starts_with(r#"{"front_version":[4,0]"#), "{json}");
        assert_eq!(serde_json::from_str::<Document>(&json).unwrap(), d);
    }
}

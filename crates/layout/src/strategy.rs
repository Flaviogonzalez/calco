//! Estrategias: cada una propone una lectura entera de la hoja, con su propia manera de
//! segmentarla y de leer cada segmento. No ven lo que proponen las otras; el juez
//! (`judge`) elige una, y el orden del registro solo desempata.
//!
//! Una estrategia nueva implementa [`Strategy`] y se suma a [`Strategies::standard`]; el
//! ejemplo `strategies` corre el registro sobre documentos del store y muestra qué gana dónde,
//! y `.without(nombre)` permite medir qué aporta cada una.

use crate::regions::{self, Region};
use crate::runs::Ink;
use crate::words::{Line, Word, union};
use crate::lattice::Rows;

/// La segmentación de las estrategias de grilla: todos los marcos, también los escalonados.
pub(crate) const GRIDS: regions::Options = regions::Options { keep_highlights: true, stepped_frames: true };
use crate::{blocks, format, table};
use ir::{BBox, Block, Figure, Heading, Source, SurfaceGeometry};

/// Lo que todas las estrategias reciben de una hoja.
pub(crate) struct Page<'a> {
    pub g: &'a SurfaceGeometry,
    pub surface: u32,
    /// Los renglones horizontales, de arriba hacia abajo.
    pub lines: Vec<Line>,
    /// El tamaño del cuerpo de la hoja.
    pub body: f32,
    /// Tolerancia de alineación de columnas.
    pub tol: f32,
    /// La caja del texto.
    pub content: BBox,
    pub ink: Ink<'a>,
}

impl Page<'_> {
    pub fn bbox(&self) -> BBox {
        BBox { x0: 0.0, y0: 0.0, x1: self.g.width, y1: self.g.height }
    }
}

/// Una parte de una propuesta: una celda o un bloque de texto, con sus palabras. Es lo que
/// mira el juez.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    pub words: Vec<Word>,
    /// La fila de tabla de la celda (un número único en la propuesta); `None` en el texto.
    pub row: Option<usize>,
    /// Dónde está una celda de datos: (tabla en `Proposal::tables`, columna, cuántas abarca).
    pub cell: Option<(usize, usize, usize)>,
    /// La tabla de la celda (de datos o de cabecera), en `Proposal::tables`.
    pub table: Option<usize>,
    /// Dónde está una celda de cabecera: (tabla, columna, cuántas abarca).
    pub head: Option<(usize, usize, usize)>,
}

/// Una tabla de una propuesta, como geometría: su caja y los bordes de sus columnas.
#[derive(Debug, Clone)]
pub(crate) struct TableGeom {
    pub bbox: BBox,
    /// De izquierda a derecha, uno más que columnas.
    pub edges: Vec<f32>,
}

/// La lectura de una hoja que propone una estrategia: los bloques en orden, con su caja, y
/// sus partes.
pub(crate) struct Proposal {
    pub placed: Vec<(BBox, Block)>,
    pub parts: Vec<Part>,
    pub tables: Vec<TableGeom>,
}

pub(crate) trait Strategy: Send + Sync {
    fn name(&self) -> &'static str;
    fn propose(&self, page: &Page) -> Proposal;
}

/// Las estrategias, en orden de desempate.
pub struct Strategies(Vec<Box<dyn Strategy>>);

impl Strategies {
    /// Regiones, la grilla de los marcos (por franjas y por renglones), las tablas por canales
    /// en blanco (solas y junto a la grilla) y la lectura lineal de antes como referencia. El orden ya no decide nada: un empate entre lecturas distintas va
    /// a cuarentena.
    pub fn standard() -> Self {
        Strategies(vec![Box::new(Regions), Box::new(Lattice), Box::new(LatticeLines), Box::new(Stream), Box::new(LatticeStream), Box::new(Linear)])
    }

    /// Sin la estrategia `name`, para medir qué aporta.
    pub fn without(mut self, name: &str) -> Self {
        self.0.retain(|s| s.name() != name);
        self
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|s| s.name()).collect()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &dyn Strategy> {
        self.0.iter().map(|s| s.as_ref())
    }
}

impl Default for Strategies {
    fn default() -> Self {
        Self::standard()
    }
}

/// La hoja cortada en regiones (marcos y bloques independientes, ver `regions`); cada una se
/// lee por su lado, en el orden del árbol de cortes.
pub(crate) struct Regions;

impl Strategy for Regions {
    fn name(&self) -> &'static str {
        "regions"
    }

    fn propose(&self, page: &Page) -> Proposal {
        read_regions(page, regions::segment(&page.lines, &page.g.strokes, page.bbox()), None, Tables::Numbers)
    }
}

/// Cada grilla dibujada como tabla: la segmentación conserva todos los marcos (también los que
/// siguen la estructura del texto vecino, que `Regions` descarta como resaltados) y cada marco
/// con bordes interiores se lee como grilla, con columnas por sus trazos verticales (ver
/// `lattice`). El resto, como en `Regions`.
pub(crate) struct Lattice;

impl Strategy for Lattice {
    fn name(&self) -> &'static str {
        "lattice"
    }

    fn propose(&self, page: &Page) -> Proposal {
        read_regions(page, regions::segment_with(&page.lines, &page.g.strokes, page.bbox(), GRIDS).0, Some(Rows::Bands), Tables::Numbers)
    }
}

/// Como `Lattice`, pero en las franjas con valores cada renglón es una fila: para las tablas
/// sin rayas entre filas cuyas filas de valores no llevan etiqueta.
pub(crate) struct LatticeLines;

impl Strategy for LatticeLines {
    fn name(&self) -> &'static str {
        "lattice_lines"
    }

    fn propose(&self, page: &Page) -> Proposal {
        read_regions(page, regions::segment_with(&page.lines, &page.g.strokes, page.bbox(), GRIDS).0, Some(Rows::Lines), Tables::Numbers)
    }
}

/// Las regiones de `Regions`, con las tablas por canales en blanco (ver `stream`) en vez de
/// por columnas de números: columnas centradas o de texto, etiquetas de varios renglones.
pub(crate) struct Stream;

impl Strategy for Stream {
    fn name(&self) -> &'static str {
        "stream"
    }

    fn propose(&self, page: &Page) -> Proposal {
        read_regions(page, regions::segment(&page.lines, &page.g.strokes, page.bbox()), None, Tables::Stream)
    }
}

/// La grilla de los marcos de `Lattice` y, fuera de ellos (y en los marcos sin bordes
/// interiores), las tablas por canales en blanco de `Stream`.
pub(crate) struct LatticeStream;

impl Strategy for LatticeStream {
    fn name(&self) -> &'static str {
        "lattice_stream"
    }

    fn propose(&self, page: &Page) -> Proposal {
        read_regions(page, regions::segment_with(&page.lines, &page.g.strokes, page.bbox(), GRIDS).0, Some(Rows::Bands), Tables::Stream)
    }
}

/// Cómo encuentra tablas el lector de texto.
#[derive(Clone, Copy)]
pub(crate) enum Tables {
    /// Columnas por los números que se repiten (`table`).
    Numbers,
    /// Columnas por los canales en blanco (`stream`).
    Stream,
}

/// La hoja entera como una sola región, de arriba hacia abajo: la lectura de antes de las
/// regiones, como referencia.
pub(crate) struct Linear;

impl Strategy for Linear {
    fn name(&self) -> &'static str {
        "linear"
    }

    fn propose(&self, page: &Page) -> Proposal {
        let whole = if page.lines.is_empty() { vec![] } else { vec![Region { cell: page.bbox(), lines: page.lines.clone(), frames: vec![] }] };
        read_regions(page, whole, None, Tables::Numbers)
    }
}

/// Una unidad de una región: un bloque suelto, o un marco con los suyos, que van juntos.
struct Unit {
    bbox: BBox,
    frame: bool,
    blocks: Vec<(BBox, Block)>,
}

/// Lee cada región con la lectura por números (tablas por columnas de números, y el resto
/// texto) y ordena: las regiones en su orden; dentro de cada una (y de cada marco), de arriba
/// hacia abajo y a igual altura de izquierda a derecha. Las figuras y las rayas sueltas van
/// al marco que las contiene, o a la región donde caen. Con `lattice`, los marcos con bordes
/// interiores se leen como grilla, con esas filas.
fn read_regions(page: &Page, regions: Vec<Region>, lattice: Option<Rows>, tables_by: Tables) -> Proposal {
    let reader = Reader { page, tables: tables_by };
    let content = page.content;
    let mut tables: Vec<TableGeom> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut cells: Vec<BBox> = Vec::new();
    let mut units: Vec<Vec<Unit>> = Vec::new();
    for r in &regions {
        // El texto suelto se alinea contra la parte del contenido que le toca a la región.
        let area = BBox { x0: content.x0.max(r.cell.x0), y0: content.y0.max(r.cell.y0), x1: content.x1.min(r.cell.x1), y1: content.y1.min(r.cell.y1) };
        let mut us: Vec<Unit> = reader.read(&r.lines, None, area, &mut tables, &mut parts).into_iter().map(|p| Unit { bbox: p.0, frame: false, blocks: vec![p] }).collect();
        for f in &r.frames {
            let grid = lattice.and_then(|rows| crate::lattice::read(f.bbox, &f.lines, &page.g.strokes, rows));
            let blocks = match grid {
                Some(grids) => grids
                    .into_iter()
                    .map(|grid| {
                        add_table(&grid, &mut tables, &mut parts);
                        (grid.bbox, Block::Table(crate::to_table(grid, &page.ink, page.surface)))
                    })
                    .collect(),
                None => reader.read(&f.lines, Some(&page.lines), f.bbox, &mut tables, &mut parts),
            };
            us.push(Unit { bbox: f.bbox, frame: true, blocks });
        }
        cells.push(r.cell);
        units.push(us);
    }
    if units.is_empty() {
        cells.push(page.bbox());
        units.push(Vec::new());
    }

    let g = page.g;
    let page_area = g.width * g.height;
    let mut extra: Vec<(BBox, Block)> = Vec::new();
    // Imágenes sin texto encima: figuras. Un escaneo con OCR no lo es.
    for img in &g.images {
        let b = img.bbox;
        let has_text = page.lines.iter().flat_map(|l| l.words.iter()).any(|w| {
            let (cx, cy) = ((w.bbox.x0 + w.bbox.x1) / 2.0, (w.bbox.y0 + w.bbox.y1) / 2.0);
            b.x0 <= cx && cx <= b.x1 && b.y0 <= cy && cy <= b.y1
        });
        if !has_text && b.area() >= 0.005 * page_area {
            extra.push((b, Block::Figure(Figure { image: img.image, caption: vec![], source: Source::on(page.surface, b) })));
        }
    }
    let boxes: Vec<BBox> = tables.iter().map(|t| t.bbox).collect();
    for b in crate::rules(&g.strokes, &page.lines, &boxes, content) {
        extra.push((b, Block::Rule { source: Source::on(page.surface, b) }));
    }
    let contains = |c: &BBox, b: &BBox| {
        let (cx, cy) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
        c.x0 <= cx && cx <= c.x1 && c.y0 <= cy && cy <= c.y1
    };
    for (b, block) in extra {
        let r = cells.iter().position(|c| contains(c, &b)).unwrap_or(cells.len() - 1);
        match units[r].iter_mut().find(|u| u.frame && contains(&u.bbox, &b)) {
            Some(u) => u.blocks.push((b, block)),
            None => units[r].push(Unit { bbox: b, frame: false, blocks: vec![(b, block)] }),
        }
    }

    let by_position = |a: &BBox, b: &BBox| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0));
    let mut placed: Vec<(BBox, Block)> = Vec::new();
    for mut us in units {
        us.sort_by(|a, b| by_position(&a.bbox, &b.bbox));
        for mut u in us {
            u.blocks.sort_by(|a, b| by_position(&a.0, &b.0));
            placed.extend(u.blocks);
        }
    }
    Proposal { placed, parts, tables }
}

/// Una tabla en la propuesta: su geometría a `tables` y sus celdas como partes, cada fila con
/// su número.
fn add_table(grid: &crate::table::Grid, tables: &mut Vec<TableGeom>, parts: &mut Vec<Part>) {
    let t = tables.len();
    tables.push(TableGeom { bbox: grid.bbox, edges: crate::grid_edges(grid) });
    let first = parts.iter().filter_map(|p| p.row).max().map_or(0, |m| m + 1);
    let head = grid.header.len();
    for (k, (id, row)) in (first..).zip(grid.header.iter().chain(grid.rows.iter().map(|r| &r.cells))).enumerate() {
        // Una cabecera centrada sobre una columna de números se pasa de sus bordes: solo las
        // celdas de datos dicen dónde está la columna.
        let body = k >= head;
        parts.extend(row.iter().enumerate().filter_map(|(c, cell)| cell.as_ref().map(|x| Part { words: x.words.clone(), row: Some(id), cell: body.then_some((t, c, x.span as usize)), table: Some(t), head: (!body).then_some((t, c, x.span as usize)) })));
    }
}

/// La lectura de un grupo de renglones: tablas (por números o por canales) y texto.
struct Reader<'a> {
    page: &'a Page<'a>,
    tables: Tables,
}

impl Reader<'_> {
    /// Los bloques de `lines`: tablas, una tras otra, y lo que queda entre ellas es texto.
    /// `area` es contra lo que se mide la alineación de los párrafos; las cajas de las tablas
    /// se suman a `tables` y cada celda y bloque de texto, a `parts`. `context`: las líneas de
    /// la hoja, cuando `lines` es un marco.
    fn read(&self, lines: &[Line], context: Option<&[Line]>, area: BBox, tables: &mut Vec<TableGeom>, parts: &mut Vec<Part>) -> Vec<(BBox, Block)> {
        let p = self.page;
        let strokes = &p.g.strokes;
        let mut placed: Vec<(BBox, Block)> = Vec::new();
        let mut text_lines: Vec<Line> = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            // Con lo que hay en `lines`; las columnas de la hoja, solo si eso no alcanza.
            let found = match self.tables {
                Tables::Numbers => table::detect(&lines[i..], None, strokes, p.tol).or_else(|| context.and_then(|c| table::detect(&lines[i..], Some(c), strokes, p.tol))),
                Tables::Stream => crate::stream::detect(&lines[i..], strokes, context.is_some()),
            };
            match found {
                Some((range, grid)) => {
                    text_lines.extend_from_slice(&lines[i..i + range.start]);
                    add_table(&grid, tables, parts);
                    placed.push((grid.bbox, Block::Table(crate::to_table(grid, &p.ink, p.surface))));
                    i += range.end;
                }
                None => {
                    text_lines.extend_from_slice(&lines[i..]);
                    break;
                }
            }
        }

        // Qué es encabezado se decide acá; su nivel, en el documento (`outline`), que ve todas
        // las hojas: un encabezado de hoja sale con nivel 0.
        let groups_of_lines = blocks::group(&text_lines);
        let line_height = format::typical_line_height(&groups_of_lines);
        for lines in &groups_of_lines {
            let ws = || lines.iter().flat_map(|l| l.words.iter());
            let size = blocks::dominant_size(ws()).unwrap_or(p.body);
            let tb = crate::text_block(lines, &p.ink, format::paragraph(lines, area, line_height), None, p.surface);
            let bbox = union(ws().map(|w| w.bbox));
            let block = if blocks::is_heading(lines, &tb.text, size, p.body) { Block::Heading(Heading { level: 0, body: tb }) } else { Block::Paragraph(tb) };
            parts.push(Part { words: ws().cloned().collect(), row: None, cell: None, table: None, head: None });
            placed.push((bbox, block));
        }
        placed
    }
}

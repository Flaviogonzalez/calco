//! Adaptador de docx: un documento de Word ya trae su estructura, así que entrega el frontend
//! directo, sin backend ni reconstructor.
//!
//! Del paquete se leen la hoja de estilos (`styles.xml`, con las fuentes del tema), la
//! numeración de listas (`numbering.xml`), el cuerpo, los encabezados y pies de cada sección,
//! las notas (`footnotes.xml`, `endnotes.xml`), las imágenes (`media/`) y las propiedades
//! (`docProps/core.xml`). La jerarquía la termina el host con lo que Word declara: los niveles
//! de los estilos de título y, en el tramo inicial, el título y el subtítulo, como en Pandoc.
//! Así un "Título 8" queda en el nivel 6, como en cualquier otro formato, y no se adivina nada
//! que Word no declare: un párrafo en negrita sin estilo de título es un párrafo.

mod body;
mod numbering;
mod styles;
mod xml;

use body::{Call, Ctx};
use broker::{Adapted, Adapter, Ctx as BrokerCtx, Output};
use ir::{Block, BlobStored, Declarations, Document, Furniture, FurnitureOn, Lineage, Margins, Note, NotePlace, PageSize, Reason, Role, Run, Section, Source, Text, Unresolved};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use xml::El;

const DOCUMENT: &str = "word/document.xml";

pub struct DocxAdapter {
    name: String,
}

impl DocxAdapter {
    pub fn new() -> Self {
        DocxAdapter { name: format!("adapter-docx@{}", env!("CARGO_PKG_VERSION")) }
    }

    fn unresolved(&self, input: &BlobStored, reason: &str, detail: impl Into<String>) -> Unresolved {
        Unresolved::new("adapter-docx", input.blob, Reason::Other(reason.into()), detail)
    }
}

impl Default for DocxAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// Las notas de una parte (`footnotes.xml`): cada `w:id` con su elemento, y las relaciones.
type NotePart = (HashMap<String, El>, HashMap<String, String>);

/// El paquete abierto, con las partes que se leen más de una vez.
struct Package<'b> {
    archive: zip::ZipArchive<Cursor<&'b [u8]>>,
}

impl Package<'_> {
    fn bytes(&mut self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let mut f = match self.archive.by_name(name) {
            Ok(f) => f,
            Err(zip::result::ZipError::FileNotFound) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let mut v = Vec::new();
        f.read_to_end(&mut v).map_err(|e| format!("{name}: {e}"))?;
        Ok(Some(v))
    }

    fn xml(&mut self, name: &str) -> Result<Option<El>, String> {
        match self.bytes(name)? {
            Some(b) => xml::parse(&String::from_utf8_lossy(&b)).map(Some).map_err(|e| format!("{name}: {e}")),
            None => Ok(None),
        }
    }

    /// Las relaciones de una parte (`word/document.xml` → `word/_rels/document.xml.rels`):
    /// `Id` → destino, relativo a `word/` o una URL.
    fn rels(&mut self, part: &str) -> Result<HashMap<String, String>, String> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let Some(root) = self.xml(&format!("{dir}/_rels/{file}.rels"))? else { return Ok(HashMap::new()) };
        Ok(root.els().filter_map(|r| Some((r.attr("Id")?.to_string(), r.attr("Target")?.trim_start_matches("/word/").to_string()))).collect())
    }
}

/// `w:sectPr` → una sección, con sus encabezados y pies.
fn section(sect: &El, from: u32, pkg: &mut Package, ctx: &Ctx, rels: &HashMap<String, String>) -> Result<Section, String> {
    let pt = |e: Option<&El>, a: &str| e.and_then(|e| e.attr(a)?.parse::<f32>().ok()).map(|v| v / 20.0);
    let sz = sect.child("pgSz");
    let mar = sect.child("pgMar");
    let page = PageSize { width: pt(sz, "w").unwrap_or(612.0), height: pt(sz, "h").unwrap_or(792.0) };
    let margins = Margins { top: pt(mar, "top").unwrap_or(72.0).abs(), right: pt(mar, "right").unwrap_or(72.0), bottom: pt(mar, "bottom").unwrap_or(72.0).abs(), left: pt(mar, "left").unwrap_or(72.0) };
    let columns = sect.child("cols").and_then(|c| c.attr("num")?.parse().ok()).unwrap_or(1u8).max(1);
    let mut furniture = |kind: &str| -> Result<Vec<Furniture>, String> {
        let mut out = Vec::new();
        for r in sect.els().filter(|e| e.name == kind) {
            let on = match r.attr("type") {
                Some("first") => FurnitureOn::First,
                Some("even") => FurnitureOn::Even,
                _ => FurnitureOn::All,
            };
            let Some(target) = r.attr("id").and_then(|id| rels.get(id)) else { continue };
            let part = format!("word/{target}");
            let Some(root) = pkg.xml(&part)? else { continue };
            let part_rels = pkg.rels(&part)?;
            let part_ctx = Ctx { rels: &part_rels, ..*ctx };
            let mut n = 0;
            let blocks = body::blocks(&root, &part_ctx, &mut || {
                n += 1;
                n - 1
            });
            if !blocks.is_empty() {
                out.push(Furniture { on, blocks });
            }
        }
        Ok(out)
    };
    let headers = furniture("headerReference")?;
    let footers = furniture("footerReference")?;
    Ok(Section { from, page, margins, columns, headers, footers })
}

/// El primer elemento de texto de un hijo de `core.xml`.
fn core_text(core: Option<&El>, name: &str) -> Option<String> {
    let t = core?.child(name)?.text();
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

impl Adapter for DocxAdapter {
    fn name(&self) -> &str {
        &self.name
    }

    /// Un zip con `word/document.xml`: un paquete OOXML de Word.
    fn claims(&self, bytes: &[u8]) -> bool {
        bytes.starts_with(b"PK\x03\x04") && zip::ZipArchive::new(Cursor::new(bytes)).is_ok_and(|a| a.file_names().any(|n| n == DOCUMENT))
    }

    fn adapt(&self, input: &BlobStored, bytes: &[u8], host: &BrokerCtx) -> Output<Adapted> {
        let archive = match zip::ZipArchive::new(Cursor::new(bytes)) {
            Ok(a) => a,
            Err(e) => return vec![Err(self.unresolved(input, "docx_unreadable", e.to_string()))],
        };
        let mut pkg = Package { archive };
        let built = (|| -> Result<(Document, Declarations), String> {
            let theme = pkg.xml("word/theme/theme1.xml")?.map(|t| styles::Theme::parse(&t)).unwrap_or_default();
            let styles = match pkg.xml("word/styles.xml")? {
                Some(s) => styles::Styles::parse(&s, theme),
                None => styles::Styles::plain(theme),
            };
            let lists = pkg.xml("word/numbering.xml")?.map(|n| numbering::Lists::parse(&n)).unwrap_or_default();
            let rels = pkg.rels(DOCUMENT)?;
            // Las imágenes, guardadas por su destino en las relaciones.
            let names: Vec<String> = pkg.archive.file_names().filter(|n| n.starts_with("word/media/")).map(String::from).collect();
            let mut media = HashMap::new();
            for name in names {
                if let Some(b) = pkg.bytes(&name)? {
                    let what = format!("{name} de {}", input.blob);
                    let h = host.put(&b, |h| Lineage { entity: h, generated_by: self.name.clone(), derived_from: vec![input.blob], provenance: Some(what) }).map_err(|e| e.to_string())?;
                    media.insert(name.trim_start_matches("word/").to_string(), h);
                }
            }
            let calls = RefCell::new(Vec::<Call>::new());
            let ctx = Ctx { styles: &styles, lists: &lists, rels: &rels, media: &media, calls: &calls };
            let root = pkg.xml(DOCUMENT)?.ok_or("sin word/document.xml")?;
            let doc_body = root.child("body").ok_or("sin w:body")?;
            let (blocks, breaks) = body::body(doc_body, &ctx);

            // El título y el subtítulo, solo del tramo inicial.
            let mut declared = Declarations::new();
            for (i, b) in blocks.iter().enumerate() {
                let Block::Paragraph(t) = b else { break };
                match styles.role(&t.style) {
                    Some(r @ (Role::Title | Role::Subtitle)) => {
                        declared.insert(i, r);
                    }
                    _ => break,
                }
            }
            let mut doc = Document::new(input.blob, None);

            // Secciones: cada `sectPr` cierra la suya en el elemento donde está.
            let element = |b: &Block| match b.source().regions.first() {
                Some(ir::Region::Element { index }) => *index,
                _ => 0,
            };
            let mut ends: Vec<(Option<u32>, El)> = breaks.into_iter().map(|(i, s)| (Some(i), s)).collect();
            if let Some(s) = doc_body.child("sectPr") {
                ends.push((None, s.clone()));
            }
            let mut from_element = 0u32;
            for (end, sect) in ends {
                let from = blocks.iter().position(|b| element(b) >= from_element).unwrap_or(blocks.len()) as u32;
                if doc.sections.last().is_none_or(|s| s.from < from) || doc.sections.is_empty() {
                    let from = if doc.sections.is_empty() { 0 } else { from };
                    doc.sections.push(section(&sect, from, &mut pkg, &ctx, &rels)?);
                }
                if let Some(e) = end {
                    from_element = e + 1;
                }
            }

            // Las notas, en el orden de sus llamadas. Una llamada adentro de una nota no se
            // sigue: Word no las permite.
            let mut parts: HashMap<NotePlace, NotePart> = HashMap::new();
            for (place, part, tag) in [(NotePlace::Foot, "word/footnotes.xml", "footnote"), (NotePlace::End, "word/endnotes.xml", "endnote")] {
                if let Some(root) = pkg.xml(part)? {
                    let by_id = root.els().filter(|e| e.name == tag).filter_map(|e| Some((e.attr("id")?.to_string(), e.clone()))).collect();
                    parts.insert(place, (by_id, pkg.rels(part)?));
                }
            }
            let called = calls.borrow().clone();
            for c in called {
                let Some((by_id, part_rels)) = parts.get(&c.place) else { continue };
                let Some(el) = by_id.get(&c.xml_id) else { continue };
                let note_ctx = Ctx { rels: part_rels, ..ctx };
                let mut n = 0;
                let blocks = body::blocks(el, &note_ctx, &mut || {
                    n += 1;
                    n - 1
                });
                doc.notes.push(Note { id: c.id, place: c.place, blocks, source: Source::element(0) });
            }

            // Propiedades.
            let core = pkg.xml("docProps/core.xml")?;
            let core = core.as_ref();
            doc.meta.authors = core_text(core, "creator").map(|c| c.split(';').map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect()).unwrap_or_default();
            doc.meta.subject = core_text(core, "subject");
            doc.meta.keywords = core_text(core, "keywords").map(|k| k.split([',', ';']).map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect()).unwrap_or_default();
            doc.meta.date = core_text(core, "created").map(|d| d.chars().take(10).collect());
            // El título de las propiedades, solo si el cuerpo no declara uno.
            if !declared.values().any(|r| *r == Role::Title)
                && let Some(t) = core_text(core, "title")
            {
                let char = styles.resolve_run(&styles.paragraph_layers(&styles.paragraph_style(None)).1);
                doc.meta.title = Some(Text { runs: vec![Run::new(t.chars().count(), char)], text: t, source: Source { regions: vec![] } });
            }
            doc.styles = styles.to_contract();
            doc.blocks = blocks;
            // Una llamada cuya nota no está en el paquete (o que está adentro de otra nota, que
            // no se sigue) no llama a nada, esté en el cuerpo, en un encabezado o pie, o en una nota.
            let ids: std::collections::HashSet<String> = doc.notes.iter().map(|n| n.id.clone()).collect();
            doc.each_text_mut(&mut |t| t.runs.iter_mut().for_each(|r| r.note = r.note.take().filter(|n| ids.contains(n))));
            Ok((doc, declared))
        })();
        match built {
            Ok((doc, declared)) => vec![Ok(Adapted::Front { document: Box::new(doc), declared })],
            Err(e) => vec![Err(self.unresolved(input, "docx_xml", e))],
        }
    }
}


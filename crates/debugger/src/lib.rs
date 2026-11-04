//! Qué hizo el engine con un documento y por qué, como datos.
//!
//! Cada [`Probe`] (sonda) mira un aspecto (el linaje, el contrato, la geometría de cada
//! hoja, la segmentación, las estrategias y el juez, las tablas, el texto, la jerarquía) y
//! devuelve [`Finding`]s: hallazgos con nivel, página, tipo, un mensaje para leer y los datos
//! en JSON para analizar. Las sondas corren sobre un [`Subject`]: un documento ya guardado en
//! el store, con su backend y su geometría; lo que decidió Layout se recalcula desde la
//! geometría (`layout::inspect`), así que describe siempre al código que corre.
//!
//! Una sonda nueva implementa [`Probe`] y se suma a [`Probes::standard`] (o a
//! [`Probes::all`] si produce mucho, como los renglones con la posición de cada palabra).
//! Las salidas (`render`) son tres: JSONL para analizar con herramientas, texto para leer y
//! un resumen que cuenta hallazgos por sonda y tipo en muchos documentos.

pub mod diff;
pub mod probes;
pub mod render;
pub mod styles;
pub mod visual;

use ir::{Back, Document, Hash, Surface, SurfaceGeometry};
use layout::inspect::Inspection;
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use std::collections::BTreeSet;
use store::Store;

/// Qué tan grave es un hallazgo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Lo que pasó, para entender.
    Info,
    /// Algo que probablemente salió mal.
    Warn,
    /// Algo que está mal: no cumple el contrato, se perdió contenido.
    Error,
}

/// Un hallazgo de una sonda sobre un documento.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// El blob original.
    pub origin: Hash,
    /// El documento.
    pub document: Hash,
    pub probe: String,
    pub level: Level,
    /// La página (desde 1), si el hallazgo es de una.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// El tipo de hallazgo dentro de la sonda (`frame`, `mixed_amounts`…): lo que se cuenta.
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub data: serde_json::Value,
}

/// Un documento guardado y todo lo que se sabe de él.
pub struct Subject<'a> {
    pub store: &'a Store,
    pub origin: Hash,
    /// De dónde vino el original (la ruta del archivo).
    pub provenance: Option<String>,
    pub document_hash: Hash,
    pub document: Document,
    pub back: Option<Back>,
    /// Las páginas (desde 1) a mirar; todas si es `None`.
    pub pages: Option<BTreeSet<u32>>,
    /// El perfil con que Layout armó el documento, leído del linaje: la inspección lo repite.
    pub profile: layout::Profile,
    geometries: Vec<OnceCell<Option<SurfaceGeometry>>>,
    inspections: Vec<OnceCell<Option<Inspection>>>,
}

impl<'a> Subject<'a> {
    /// El documento `document` del store, con su backend si tiene.
    pub fn open(store: &'a Store, document: Hash, pages: Option<BTreeSet<u32>>) -> std::io::Result<Self> {
        let doc: Document = store.get_json(&document)?;
        let back: Option<Back> = doc.back.map(|h| store.get_json(&h)).transpose()?;
        let n = back.as_ref().map_or(0, |b| b.surfaces.len());
        let provenance = describe(store, &doc.origin);
        let profile = store.lineage(&document).ok().and_then(|l| layout::Profile::of_reconstructor(&l.generated_by)).unwrap_or_default();
        Ok(Subject {
            store,
            origin: doc.origin,
            provenance,
            document_hash: document,
            document: doc,
            back,
            pages,
            profile,
            geometries: (0..n).map(|_| OnceCell::new()).collect(),
            inspections: (0..n).map(|_| OnceCell::new()).collect(),
        })
    }

    /// Las páginas a mirar (desde 1), en orden.
    pub fn pages(&self) -> Vec<u32> {
        (1..=self.geometries.len() as u32).filter(|p| self.pages.as_ref().is_none_or(|ps| ps.contains(p))).collect()
    }

    pub fn surface(&self, page: u32) -> Option<&Surface> {
        self.back.as_ref()?.surfaces.get(page as usize - 1)
    }

    /// La geometría de la página, si se dibujó.
    pub fn geometry(&self, page: u32) -> Option<&SurfaceGeometry> {
        let i = page as usize - 1;
        self.geometries.get(i)?.get_or_init(|| match self.surface(page) {
            Some(Surface::Drawn { geometry, .. }) => self.store.get_json(geometry).ok(),
            _ => None,
        })
        .as_ref()
    }

    /// Lo que Layout decide en la página, recalculado desde su geometría.
    pub fn inspection(&self, page: u32) -> Option<&Inspection> {
        let i = page as usize - 1;
        self.inspections.get(i)?.get_or_init(|| self.geometry(page).map(|g| layout::inspect::inspect(g, page - 1, &self.profile))).as_ref()
    }

    /// Un hallazgo de la sonda `probe` sobre este documento.
    pub fn finding(&self, probe: &str, level: Level, page: Option<u32>, kind: &str, message: impl Into<String>, data: serde_json::Value) -> Finding {
        Finding { origin: self.origin, document: self.document_hash, probe: probe.into(), level, page, kind: kind.into(), message: message.into(), data }
    }
}

/// De dónde vino un blob, para leer: su procedencia, precedida por la de sus padres si está
/// anidado ("balance.pdf › revisión 0 de …").
pub fn describe(store: &Store, h: &Hash) -> Option<String> {
    let l = store.lineage(h).ok()?;
    let own = l.provenance.clone();
    match l.derived_from.first().and_then(|p| describe(store, p)) {
        Some(parent) => Some(match own {
            Some(o) => format!("{parent} › {o}"),
            None => parent,
        }),
        None => own,
    }
}

/// Los documentos que salieron de un blob, bajando por el linaje: las hojas del árbol que son
/// un `Document`.
pub fn documents_of(store: &Store, origin: &Hash) -> std::io::Result<Vec<Hash>> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![*origin];
    while let Some(h) = stack.pop() {
        if !seen.insert(h.to_string()) {
            continue;
        }
        let kids = store.derived(&h)?;
        if kids.is_empty() {
            if h != *origin && store.get_json::<Document>(&h).is_ok() {
                out.push(h);
            }
        } else {
            stack.extend(kids);
        }
    }
    out.sort_by_key(|h| h.to_string());
    Ok(out)
}

pub trait Probe: Send + Sync {
    fn name(&self) -> &'static str;
    /// Qué mira, en una línea.
    fn about(&self) -> &'static str;
    /// Si produce mucho (una entrada por renglón, por bloque): fuera de `standard`.
    fn heavy(&self) -> bool {
        false
    }
    fn run(&self, subject: &Subject, out: &mut Vec<Finding>);
}

/// Las sondas, en el orden en que corren.
pub struct Probes(Vec<Box<dyn Probe>>);

impl Probes {
    pub fn new() -> Self {
        Probes(Vec::new())
    }

    pub fn probe(mut self, p: impl Probe + 'static) -> Self {
        self.0.push(Box::new(p));
        self
    }

    /// Todas, también las que producen mucho.
    pub fn all() -> Self {
        use probes::*;
        Probes::new()
            .probe(Lineage)
            .probe(Contract)
            .probe(Geometry)
            .probe(Lines)
            .probe(Strokes)
            .probe(Segmentation)
            .probe(Stream)
            .probe(Strategies)
            .probe(Tables)
            .probe(Text)
            .probe(Headings)
            .probe(Blocks)
            .probe(Proposals)
            .probe(styles::Styles)
    }

    /// Las que no producen mucho.
    pub fn standard() -> Self {
        let mut p = Probes::all();
        p.0.retain(|p| !p.heavy());
        p
    }

    /// Solo las nombradas, en el orden de `all`.
    pub fn only(names: &[&str]) -> Self {
        let mut p = Probes::all();
        p.0.retain(|p| names.contains(&p.name()));
        p
    }

    /// Sin la sonda `name`.
    pub fn without(mut self, name: &str) -> Self {
        self.0.retain(|p| p.name() != name);
        self
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|p| p.name()).collect()
    }

    /// Nombre, si es pesada y qué mira, de cada sonda.
    pub fn describe(&self) -> Vec<(&'static str, bool, &'static str)> {
        self.0.iter().map(|p| (p.name(), p.heavy(), p.about())).collect()
    }

    /// Corre todas las sondas sobre el documento.
    pub fn run(&self, subject: &Subject) -> Vec<Finding> {
        let mut out = Vec::new();
        for p in &self.0 {
            p.run(subject, &mut out);
        }
        out
    }
}

impl Default for Probes {
    fn default() -> Self {
        Self::standard()
    }
}

/// Páginas desde una especificación como `3,5-7`. `None` si no se entiende.
pub fn parse_pages(spec: &str) -> Option<BTreeSet<u32>> {
    let mut out = BTreeSet::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                if a == 0 || b < a {
                    return None;
                }
                out.extend(a..=b);
            }
            None => {
                let p: u32 = part.parse().ok()?;
                if p == 0 {
                    return None;
                }
                out.insert(p);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_spec_accepts_lists_and_ranges() {
        assert_eq!(parse_pages("3,5-7").unwrap().into_iter().collect::<Vec<_>>(), [3, 5, 6, 7]);
        assert!(parse_pages("0").is_none());
        assert!(parse_pages("7-5").is_none());
        assert!(parse_pages("x").is_none());
    }

    #[test]
    fn standard_leaves_out_heavy_probes() {
        let all = Probes::all().names();
        let std = Probes::standard().names();
        assert!(std.len() < all.len());
        assert!(!std.contains(&"lines"));
        assert_eq!(Probes::only(&["tables", "lineage"]).names(), ["lineage", "tables"]);
    }
}

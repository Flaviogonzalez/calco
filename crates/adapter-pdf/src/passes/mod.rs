//! Pasadas de normalización: de la geometría cruda de una página a la IR común. Son
//! transformaciones del backend al backend, un punto de extensión interno del adaptador: él
//! las corre sobre cada página (y aporta lo que necesiten, como el render para el OCR).
//!
//! Cada patrón medido en Estructura tiene que estar cubierto: o por una pasada que corrige
//! la IR, o por una etapa posterior que lo resuelve (y entonces la IR no se toca). Un patrón
//! sin cobertura va a cuarentena con la página, en vez de seguir con una IR que se sabe mala.
//!
//! Si ninguna pasada cambia nada, la IR es el mismo blob que la geometría cruda.

pub mod tesseract;

use broker::{Ctx, Output};
use ir::{Hash, Lineage, PassRun, Reason, Surface, SurfaceGeometry, Unresolved};
use std::collections::BTreeMap;

/// Una superficie a normalizar: la unidad de trabajo de las pasadas, adentro de un adaptador.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceJob {
    /// El blob del documento.
    pub origin: Hash,
    /// Su índice en el documento.
    pub surface: u32,
    pub raw_geometry: Hash,
    /// Medidas crudas (contadores, proporciones) por nombre.
    pub measures: BTreeMap<String, f64>,
    /// Patrones que esas medidas activan.
    pub patterns: Vec<String>,
}

/// Una corrección de la IR para un patrón. Tiene que ser determinista: misma página, mismo
/// resultado (es lo que permite que el store direccionado por contenido sea idempotente).
pub trait Pass {
    fn name(&self) -> &str;
    fn version(&self) -> &str;
    /// Modelo que usa, con su versión, si usa uno (OCR).
    fn model(&self) -> Option<String> {
        None
    }
    fn apply(&self, job: &SurfaceJob, geometry: SurfaceGeometry, ctx: &Ctx) -> Result<SurfaceGeometry, (Reason, String)>;
}

pub enum Coverage<'a> {
    Pass(Box<dyn Pass + 'a>),
    /// El patrón no requiere corregir la IR: lo resuelve la etapa nombrada.
    Downstream(&'static str),
}

/// Qué cubre cada patrón, en orden de ejecución.
pub struct Registry<'a> {
    entries: Vec<(&'static str, Coverage<'a>)>,
}

impl<'a> Registry<'a> {
    pub fn new() -> Self {
        Registry { entries: Vec::new() }
    }

    pub fn pass(mut self, pattern: &'static str, pass: impl Pass + 'a) -> Self {
        self.entries.push((pattern, Coverage::Pass(Box::new(pass))));
        self
    }

    pub fn downstream(mut self, pattern: &'static str, by: &'static str) -> Self {
        self.entries.push((pattern, Coverage::Downstream(by)));
        self
    }

    pub fn covers(&self, pattern: &str) -> bool {
        self.entries.iter().any(|(p, _)| *p == pattern)
    }

    /// Cobertura de los patrones conocidos. El OCR se suma solo si se encontró un motor.
    pub fn standard(ocr: Option<Box<dyn Pass + 'a>>) -> Self {
        let mut r = Registry::new()
            // Ya trae OCR previo: se usa ese texto y no se vuelve a reconocer.
            .downstream("invisible_text_over_image", "layout")
            // El PDF no dibuja espacios: las palabras se cortan por geometría en Layout.
            .downstream("loose_glyphs", "layout");
        if let Some(ocr) = ocr {
            r.entries.push(("no_text_layer", Coverage::Pass(ocr)));
        }
        r
    }
}

impl Default for Registry<'_> {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Passes<'a> {
    registry: Registry<'a>,
    name: String,
}

impl<'a> Passes<'a> {
    pub fn new(registry: Registry<'a>) -> Self {
        Passes { registry, name: format!("passes@{}", env!("CARGO_PKG_VERSION")) }
    }
}

impl Passes<'_> {
    /// Nombre con versión, para el linaje.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Las pasadas que piden los patrones de la página, en orden; la geometría corregida queda
    /// guardada con su linaje hasta la cruda.
    pub fn run(&self, job: SurfaceJob, ctx: &Ctx) -> Output<Surface> {
        let fail = |reason, detail: String| Unresolved::new("passes", job.raw_geometry, reason, detail).on_surface(job.surface);

        let uncovered: Vec<&str> = job.patterns.iter().map(String::as_str).filter(|p| !self.registry.covers(p)).collect();
        if !uncovered.is_empty() {
            return vec![Err(fail(Reason::PatternWithoutPass, uncovered.join(", ")))];
        }

        let to_run: Vec<&dyn Pass> = self
            .registry
            .entries
            .iter()
            .filter(|(pattern, _)| job.patterns.iter().any(|p| p == pattern))
            .filter_map(|(_, c)| match c {
                Coverage::Pass(p) => Some(p.as_ref()),
                Coverage::Downstream(_) => None,
            })
            .collect();
        if to_run.is_empty() {
            return vec![Ok(Surface::Drawn { geometry: job.raw_geometry, passes: vec![] })];
        }

        let mut geometry: SurfaceGeometry = match ctx.get_json(&job.raw_geometry) {
            Ok(g) => g,
            Err(e) => return vec![Err(fail(Reason::Other("store".into()), e.to_string()))],
        };
        let mut runs = Vec::new();
        for pass in to_run {
            geometry = match pass.apply(&job, geometry, ctx) {
                Ok(g) => g,
                Err((reason, detail)) => return vec![Err(fail(reason, format!("{}: {detail}", pass.name())))],
            };
            runs.push(PassRun { pass: pass.name().into(), version: pass.version().into(), model: pass.model() });
        }

        let by = runs.iter().map(|r| format!("{}@{}", r.pass, r.version)).collect::<Vec<_>>().join(" + ");
        let stored = ctx.put_json(&geometry, |h| Lineage {
            entity: h,
            generated_by: format!("{} ({by})", self.name),
            derived_from: vec![job.raw_geometry],
            provenance: Some(format!("superficie {} de {}", job.surface, job.origin)),
        });
        match stored {
            Ok(h) => vec![Ok(Surface::Drawn { geometry: h, passes: runs })],
            Err(e) => vec![Err(fail(Reason::Other("store".into()), e.to_string()))],
        }
    }
}

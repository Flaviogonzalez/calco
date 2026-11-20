//! Arnés de experimentos: lee las superficies que dejó una corrida del engine (los
//! `back.ready` que imprimió `engine run`) y presta utilidades chicas para medir.
//!
//! Los experimentos viven en `examples/`, uno por archivo, y cada rama `exp/*` agrega el
//! suyo. Las conclusiones van en `docs/experimentos/`.

pub mod ml;

use ir::{Back, BackReady, Hash, Surface};
use std::io::BufRead;
use std::path::Path;
use store::Store;

/// Una superficie dibujada de un documento.
#[derive(Debug, Clone)]
pub struct Drawn {
    pub origin: Hash,
    pub surface: u32,
    pub geometry: Hash,
    pub normalized: Option<Hash>,
    /// Si le corrió alguna pasada (OCR).
    pub passed: bool,
}

/// Los `back.ready` de un archivo JSONL.
pub fn ready(path: &Path) -> Vec<BackReady> {
    let f = std::fs::File::open(path).expect("archivo de back.ready");
    std::io::BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()).collect()
}

/// Las superficies dibujadas de todos los documentos de `ready`, en orden.
pub fn drawn(store: &Store, ready: &[BackReady]) -> Vec<Drawn> {
    let mut out = Vec::new();
    for r in ready {
        let back: Back = store.get_json(&r.back).expect("back en el store");
        let normal: ir::Normalized = store.get_json(&r.normalized).expect("normalized en el store");
        for (i, s) in back.surfaces.iter().enumerate() {
            if let Surface::Drawn { geometry, passes } = s {
                let normalized = match normal.surfaces.get(i) {
                    Some(ir::NormalRef::Drawn { normal }) => Some(*normal),
                    _ => None,
                };
                out.push(Drawn { origin: r.origin, surface: i as u32, geometry: *geometry, normalized, passed: !passes.is_empty() });
            }
        }
    }
    out
}

/// Partición estable por documento: `true` si el documento va a prueba (≈ `test_pct` %).
/// Partir por documento, no por hoja, evita que el mismo generador quede en los dos lados.
pub fn is_test(origin: &Hash, test_pct: u8) -> bool {
    let s = origin.to_string();
    let tail = u32::from_str_radix(&s[s.len() - 6..], 16).unwrap_or(0);
    (tail % 100) < test_pct as u32
}

/// Precisión, cobertura y F1 a partir de verdaderos positivos, falsos positivos y falsos negativos.
pub fn prf(tp: usize, fp: usize, fneg: usize) -> (f64, f64, f64) {
    let p = tp as f64 / (tp + fp).max(1) as f64;
    let r = tp as f64 / (tp + fneg).max(1) as f64;
    let f = if p + r > 0.0 { 2.0 * p * r / (p + r) } else { 0.0 };
    (p, r, f)
}

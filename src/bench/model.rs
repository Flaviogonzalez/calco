//! El modelo de capacidad: con el costo de cada página medido en una corrida de un worker y la
//! curva de escala, cuánta máquina hace falta.
//!
//! - **Lote** (vender datos): importan las páginas por hora y el costo por página. Una cola de
//!   páginas de todos los documentos y un worker por núcleo físico.
//! - **Interactivo** (procesar datos): importa cuánto tarda un documento. Sus páginas se reparten
//!   entre K workers; la extracción sigue en serie (lock de pdfium) y el resto se agenda en
//!   paralelo.

use super::{Report, Scaling};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    /// Costo medio de una página con un worker, y por ruta.
    pub page_ms: f64,
    pub route_ms: BTreeMap<String, f64>,
    /// Proporción de páginas de cada ruta en el conjunto medido.
    pub route_share: BTreeMap<String, f64>,
    pub batch: Vec<BatchPoint>,
    /// Páginas por hora y por núcleo según la proporción de páginas con OCR.
    pub mix: Vec<MixPoint>,
    pub interactive: Vec<LatencyPoint>,
    /// Un documento de 100 páginas con la mezcla medida.
    pub hundred_pages: Vec<LatencyPoint>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchPoint {
    pub cores: usize,
    pub efficiency: f64,
    pub pages_per_hour: f64,
    pub core_hours_per_million: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixPoint {
    pub ocr_share: f64,
    pub pages_per_hour_per_core: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LatencyPoint {
    pub workers: usize,
    pub p50_s: f64,
    pub p95_s: f64,
    pub max_s: f64,
}

/// La eficiencia con `n` workers según la curva medida, interpolada, con el modo (hilos o
/// procesos) que mejor dio en ese punto; más allá del último punto medido se usa el último.
pub fn efficiency(s: Option<&Scaling>, n: usize) -> f64 {
    let Some(s) = s else { return 1.0 };
    if n <= 1 {
        return 1.0;
    }
    ["procs", "threads"].iter().filter_map(|kind| curve(s, kind, n)).fold(None, |best: Option<f64>, e| Some(best.map_or(e, |b| b.max(e)))).unwrap_or(1.0)
}

fn curve(s: &Scaling, kind: &str, n: usize) -> Option<f64> {
    let mut pts: Vec<(usize, f64)> = s.points.iter().filter(|p| p.kind == kind && p.efficiency > 0.0).map(|p| (p.n, p.efficiency)).collect();
    if pts.is_empty() {
        return None;
    }
    // Un worker es la eficiencia 1 por definición, se haya medido o no en este modo.
    if pts.iter().all(|p| p.0 != 1) {
        pts.push((1, 1.0));
    }
    pts.sort_by_key(|p| p.0);
    let last = *pts.last()?;
    if n >= last.0 {
        return Some(last.1);
    }
    pts.windows(2).find(|w| (w[0].0..=w[1].0).contains(&n)).map(|w| {
        let ((a, ea), (b, eb)) = (w[0], w[1]);
        ea + (eb - ea) * (n - a) as f64 / (b - a) as f64
    })
}

/// Cuánto tarda en terminar una lista de tareas con `k` workers, asignando la más larga primero
/// al worker más libre.
pub fn makespan(costs: &[f64], k: usize) -> f64 {
    let mut sorted = costs.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a));
    let mut load = vec![0.0f64; k.max(1)];
    for c in sorted {
        let i = load.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(i, _)| i);
        load[i] += c;
    }
    load.into_iter().fold(0.0, f64::max)
}

const CORES: [usize; 6] = [1, 8, 16, 32, 64, 128];
const WORKERS: [usize; 6] = [1, 2, 4, 8, 16, 32];

pub fn build(r: &Report, scaling: Option<&Scaling>) -> Model {
    let mut notes = Vec::new();
    if r.jobs != 1 {
        notes.push(format!("la corrida usó {} hilos: los costos por página incluyen competencia por la máquina; para el modelo conviene una de 1", r.jobs));
    }
    if scaling.is_none() {
        notes.push("sin curva de escala: se supone eficiencia 1 (optimista)".into());
    }
    let costs: Vec<f64> = r.page_costs.iter().map(|p| p.extract_ms + p.surface_ms).collect();
    let page_ms = costs.iter().sum::<f64>() / costs.len().max(1) as f64;
    let mut by_route: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for p in &r.page_costs {
        by_route.entry(p.action.clone()).or_default().push(p.extract_ms + p.surface_ms);
    }
    let n = costs.len().max(1) as f64;
    let route_ms: BTreeMap<String, f64> = by_route.iter().map(|(k, v)| (k.clone(), v.iter().sum::<f64>() / v.len() as f64)).collect();
    let route_share: BTreeMap<String, f64> = by_route.iter().map(|(k, v)| (k.clone(), v.len() as f64 / n)).collect();

    let batch = CORES
        .iter()
        .map(|&c| {
            let e = efficiency(scaling, c);
            let per_core = 3_600_000.0 / page_ms.max(1e-9);
            BatchPoint { cores: c, efficiency: e, pages_per_hour: per_core * c as f64 * e, core_hours_per_million: 1e6 * page_ms / 3_600_000.0 / e.max(1e-9) }
        })
        .collect();

    // Con OCR: las rutas que leen la página; sin: las demás.
    let ocr_cost = mean_of(&by_route, |k| k.starts_with("Ocr"));
    let native_cost = mean_of(&by_route, |k| !k.starts_with("Ocr"));
    let mix = match (ocr_cost, native_cost) {
        (Some(o), Some(nat)) => [0.0, 0.05, 0.2, 0.5, 1.0].iter().map(|&s| MixPoint { ocr_share: s, pages_per_hour_per_core: 3_600_000.0 / ((1.0 - s) * nat + s * o) }).collect(),
        _ => {
            notes.push("el conjunto no tiene páginas con y sin OCR: no hay tabla de mezcla".into());
            Vec::new()
        }
    };

    // Interactivo: por documento, abrir + extraer en serie + agendar el resto en K workers.
    let mut docs: BTreeMap<&str, (f64, f64, Vec<f64>)> = BTreeMap::new();
    for d in &r.doc_costs {
        docs.entry(d.doc.as_str()).or_default().0 = d.open_ms;
    }
    for p in &r.page_costs {
        let e = docs.entry(p.doc.as_str()).or_default();
        e.1 += p.extract_ms;
        e.2.push(p.surface_ms);
    }
    let interactive = WORKERS
        .iter()
        .map(|&k| {
            let lat: Vec<f64> = docs.values().map(|(open, extract, rest)| (open + extract + makespan(rest, k)) / 1000.0).collect();
            latency(k, lat)
        })
        .collect();
    // Un documento de 100 páginas armado con páginas tomadas a intervalos parejos de todo el
    // conjunto, para que tenga la mezcla medida y no la del primer documento.
    let n = r.page_costs.len();
    let hundred: Vec<&super::PageCost> = if n == 0 { Vec::new() } else { (0..100).map(|i| &r.page_costs[i * n / 100 % n]).collect() };
    let open = r.doc_costs.iter().map(|d| d.open_ms).sum::<f64>() / r.doc_costs.len().max(1) as f64;
    let extract: f64 = hundred.iter().map(|p| p.extract_ms).sum();
    let rest: Vec<f64> = hundred.iter().map(|p| p.surface_ms).collect();
    let hundred_pages = WORKERS
        .iter()
        .map(|&k| {
            let t = (open + extract + makespan(&rest, k)) / 1000.0;
            LatencyPoint { workers: k, p50_s: t, p95_s: t, max_s: t }
        })
        .collect();
    Model { page_ms, route_ms, route_share, batch, mix, interactive, hundred_pages, notes }
}

fn mean_of(by_route: &BTreeMap<String, Vec<f64>>, keep: impl Fn(&str) -> bool) -> Option<f64> {
    let xs: Vec<f64> = by_route.iter().filter(|(k, _)| keep(k)).flat_map(|(_, v)| v.iter().copied()).collect();
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

fn latency(workers: usize, mut xs: Vec<f64>) -> LatencyPoint {
    xs.sort_by(f64::total_cmp);
    if xs.is_empty() {
        return LatencyPoint { workers, p50_s: 0.0, p95_s: 0.0, max_s: 0.0 };
    }
    let at = |q: f64| xs[((xs.len() - 1) as f64 * q).round() as usize];
    LatencyPoint { workers, p50_s: at(0.5), p95_s: at(0.95), max_s: *xs.last().unwrap() }
}

/// El modelo en texto, para leerlo en la terminal.
pub fn render(m: &Model) -> String {
    let mut s = String::new();
    s += &format!("Costo medio por página (1 worker): {:.0} ms\n", m.page_ms);
    for (k, v) in &m.route_ms {
        s += &format!("  {k:<12} {v:>9.0} ms  ({:.0}% de las páginas)\n", m.route_share.get(k).unwrap_or(&0.0) * 100.0);
    }
    s += "\nLote (un worker por núcleo físico)\n  núcleos  eficiencia  páginas/hora  horas-núcleo por millón\n";
    for b in &m.batch {
        s += &format!("  {:>7}  {:>10.2}  {:>12.0}  {:>23.0}\n", b.cores, b.efficiency, b.pages_per_hour, b.core_hours_per_million);
    }
    if !m.mix.is_empty() {
        s += "\nSegún la proporción de páginas con OCR\n  OCR    páginas/hora/núcleo\n";
        for x in &m.mix {
            s += &format!("  {:>4.0}%  {:>19.0}\n", x.ocr_share * 100.0, x.pages_per_hour_per_core);
        }
    }
    s += "\nInteractivo: latencia por documento del conjunto\n  workers   p50 s   p95 s   máx s\n";
    for l in &m.interactive {
        s += &format!("  {:>7}  {:>6.1}  {:>6.1}  {:>6.1}\n", l.workers, l.p50_s, l.p95_s, l.max_s);
    }
    s += "\nInteractivo: un documento de 100 páginas con la mezcla medida\n  workers   segundos\n";
    for l in &m.hundred_pages {
        s += &format!("  {:>7}  {:>9.1}\n", l.workers, l.p50_s);
    }
    for n in &m.notes {
        s += &format!("\nnota: {n}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::ScalePoint;

    #[test]
    fn longest_first_scheduling() {
        assert_eq!(makespan(&[3.0, 3.0, 2.0, 2.0, 2.0], 2), 7.0, "LPT es una aproximación: el óptimo es 6");
        assert_eq!(makespan(&[4.0, 3.0, 3.0, 2.0], 2), 6.0);
        assert_eq!(makespan(&[10.0, 1.0, 1.0], 8), 10.0, "la página más cara manda");
        assert_eq!(makespan(&[], 4), 0.0);
    }

    #[test]
    fn efficiency_is_interpolated_and_held_after_the_last_point() {
        let p = |n, e| ScalePoint { kind: "procs".into(), n, wall_ms: 0.0, pages: 0, pages_per_s: 0.0, speedup: 0.0, efficiency: e, peak_mem_mb: 0.0 };
        let s = Scaling { set: String::new(), points: vec![p(1, 1.0), p(4, 0.8), p(8, 0.6)] };
        assert!((efficiency(Some(&s), 6) - 0.7).abs() < 1e-9);
        assert_eq!(efficiency(Some(&s), 64), 0.6);
        assert_eq!(efficiency(None, 64), 1.0);
        // Con los dos modos medidos gana el mejor en cada punto.
        let t = |n, e| ScalePoint { kind: "threads".into(), n, wall_ms: 0.0, pages: 0, pages_per_s: 0.0, speedup: 0.0, efficiency: e, peak_mem_mb: 0.0 };
        let both = Scaling { set: String::new(), points: vec![t(1, 1.0), t(8, 0.9), p(8, 0.5)] };
        assert!((efficiency(Some(&both), 8) - 0.9).abs() < 1e-9);
    }
}

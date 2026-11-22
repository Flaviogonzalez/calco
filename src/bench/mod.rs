//! El benchmark: cuánto cuesta cada etapa y cada ruta, cómo escala, cuánta memoria usa un
//! worker y, con eso, cuánta máquina hace falta para un volumen dado, tanto en lote como en
//! pedidos interactivos. También mide calidad: contra la verdad en el conjunto sintético, y
//! contra una corrida de referencia en un conjunto fijo del corpus.
//!
//! Corre la política declarativa con el [`crate::runner`], así que sirve para cualquier corpus
//! que tenga la suya.

pub mod model;
pub mod synth;

use crate::events::{Event, Recorder, Sink, Stage};
use crate::helpers::par_map;
use crate::ir::Outcome;
use crate::pdf::Doc;
use crate::runner::{Engine, Record};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Un PDF del conjunto, con su verdad si es sintético.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    /// El nombre con el que aparece en el reporte: relativo a la raíz del conjunto.
    pub name: String,
    pub truth: Option<String>,
}

/// Un conjunto: una carpeta (sus PDFs, con `<nombre>.truth.txt` si existe) o un manifiesto (una
/// ruta por línea; `# root: <carpeta>` fija la raíz, relativa al manifiesto).
pub fn load_set(spec: &Path) -> Result<Vec<Item>, String> {
    let item = |root: &Path, rel: &str| {
        let path = root.join(rel);
        let truth = std::fs::read_to_string(path.with_extension("truth.txt")).ok();
        Item { path, name: rel.replace('\\', "/"), truth }
    };
    if spec.is_dir() {
        let mut names: Vec<String> = std::fs::read_dir(spec).map_err(|e| e.to_string())?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.to_lowercase().ends_with(".pdf")).collect();
        names.sort();
        return Ok(names.iter().map(|n| item(spec, n)).collect());
    }
    let text = std::fs::read_to_string(spec).map_err(|e| format!("{}: {e}", spec.display()))?;
    let base = spec.parent().unwrap_or(Path::new("."));
    let mut root = base.to_path_buf();
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(r) = line.strip_prefix("# root:") {
            root = base.join(r.trim());
        } else if !line.starts_with('#') {
            out.push(item(&root, line));
        }
    }
    Ok(out)
}

/// La parte `k` de `n` de un conjunto, para repartirlo entre procesos. Se reparte por página y no
/// por documento, como reparte el servidor: con documentos de tamaños muy distintos, repartir
/// documentos deja a un proceso con el más grande y a los demás esperando.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shard {
    pub k: usize,
    pub n: usize,
}

impl Shard {
    /// Todo el conjunto.
    pub const ALL: Shard = Shard { k: 0, n: 1 };

    /// `"k/n"`.
    pub fn parse(s: &str) -> Option<Shard> {
        let (k, n) = s.split_once('/')?;
        let (k, n): (usize, usize) = (k.parse().ok()?, n.parse().ok()?);
        (n > 0 && k < n).then_some(Shard { k, n })
    }

    /// Si la página número `i` del conjunto (contando todas las de todos los documentos en
    /// orden) le toca a esta parte.
    pub fn takes(&self, i: usize) -> bool {
        i % self.n == self.k
    }
}

/// Mínimo, media, percentiles y máximo de una lista de tiempos.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Dist {
    pub count: usize,
    pub total_ms: f64,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

impl Dist {
    pub fn of(mut xs: Vec<f64>) -> Self {
        if xs.is_empty() {
            return Dist::default();
        }
        xs.sort_by(f64::total_cmp);
        let at = |q: f64| xs[((xs.len() - 1) as f64 * q).round() as usize];
        let total: f64 = xs.iter().sum();
        Dist { count: xs.len(), total_ms: total, mean_ms: total / xs.len() as f64, p50_ms: at(0.5), p95_ms: at(0.95), max_ms: *xs.last().unwrap() }
    }
}

/// El costo de una página: la extracción (en serie, bajo el lock de pdfium) y el resto.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageCost {
    pub doc: String,
    pub surface: u32,
    pub action: String,
    pub extract_ms: f64,
    pub surface_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocCost {
    pub doc: String,
    pub pages: u32,
    pub open_ms: f64,
}

/// Contra la verdad del conjunto sintético.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TruthScore {
    pub pages: usize,
    /// Tasa de error por carácter: media y peor página.
    pub cer_mean: f64,
    pub cer_max: f64,
    pub amounts_found: usize,
    pub amounts_expected: usize,
    pub by_doc: BTreeMap<String, DocScore>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DocScore {
    pub cer: f64,
    pub amounts_found: usize,
    pub amounts_expected: usize,
}

/// Lo que mide una corrida.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub set: String,
    pub policy: String,
    /// Hilos de la corrida. El modelo de capacidad quiere una corrida con 1: el costo de una
    /// página sin competir por la máquina.
    pub jobs: usize,
    pub wall_ms: f64,
    pub docs: usize,
    pub pages: usize,
    pub peak_mem_mb: f64,
    pub ocr_model: String,
    /// Lo que cuesta llamar al OCR sin nada que leer: cargar el proceso y el modelo.
    pub ocr_fixed_ms: f64,
    pub stages: BTreeMap<String, Dist>,
    pub routes: BTreeMap<String, Dist>,
    pub page_costs: Vec<PageCost>,
    pub doc_costs: Vec<DocCost>,
    pub records: Vec<Record>,
    pub truth: Option<TruthScore>,
    pub failures: Vec<String>,
}

fn stage_name(s: &Stage) -> String {
    match s {
        Stage::Other(o) => o.clone(),
        s => serde_json::to_value(s).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(),
    }
}

/// Corre el conjunto, o la parte `shard` de sus páginas. Las páginas de varios documentos van a
/// la misma cola (así trabaja un lote), de a ventanas de documentos para no tenerlos todos
/// abiertos. Con una parte, la verdad se compara solo contra las páginas que le tocaron, así que
/// el error por carácter de una parte no vale como medida de calidad.
pub fn run(engine: &Engine, items: &[Item], jobs: usize, shard: Shard, set: &str, policy: &str, extra: &dyn Sink) -> Report {
    let rec = Recorder::default();
    let both = crate::events::Each(|e: Event| {
        extra.emit(e.clone());
        rec.emit(e);
    });
    let start = Instant::now();
    let mut records = Vec::new();
    let mut texts: BTreeMap<(String, u32), String> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut pages_total = 0;
    let mut seen = 0usize;
    let window = (jobs * 2).max(2);
    for chunk in items.chunks(window) {
        let bytes: Vec<(usize, Vec<u8>)> = chunk.iter().enumerate().filter_map(|(k, it)| std::fs::read(&it.path).map_err(|e| failures.push(format!("{}: {e}", it.name))).ok().map(|b| (k, b))).collect();
        let docs: Vec<(usize, Doc)> = bytes.iter().filter_map(|(k, b)| crate::runner::open(engine.pdfium, b, &chunk[*k].name, &both).map_err(|f| failures.push(format!("{}: {f}", chunk[*k].name))).ok().map(|d| (*k, d))).collect();
        let mut jobs_list = Vec::new();
        for (k, d) in &docs {
            for i in 0..d.pages() {
                seen += 1;
                if !shard.takes(seen - 1) {
                    continue;
                }
                let g = crate::events::timed(&both, &chunk[*k].name, i, Stage::Extract, || d.geometry(i));
                jobs_list.push((*k, d, i, g));
            }
        }
        pages_total += jobs_list.len();
        let out = par_map(jobs, jobs_list, || (), |_, (k, d, i, g)| (k, engine.page(d, &chunk[k].name, i, g, &both)));
        for (k, (surface, record)) in out {
            if let Outcome::Drawn { normal } = &surface.outcome {
                texts.insert((chunk[k].name.clone(), surface.index), normal.text());
            }
            records.push(record);
        }
    }
    let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
    let events = rec.take();
    let (ocr_model, ocr_fixed_ms) = match &engine.ocr {
        Ok(o) => (o.model().to_string(), ocr_fixed_cost(o)),
        Err(e) => (format!("sin OCR: {e}"), 0.0),
    };
    let mut report = Report {
        set: set.to_string(),
        policy: policy.to_string(),
        jobs,
        wall_ms,
        docs: items.len(),
        pages: pages_total,
        peak_mem_mb: peak_memory_mb(),
        ocr_model,
        ocr_fixed_ms,
        stages: BTreeMap::new(),
        routes: BTreeMap::new(),
        page_costs: Vec::new(),
        doc_costs: Vec::new(),
        records,
        truth: None,
        failures,
    };
    summarize(&mut report, &events);
    report.truth = score(items, &texts);
    report
}

/// Lo que se deriva de los eventos: distribuciones por etapa y por ruta, y el costo de cada
/// página y documento.
fn summarize(r: &mut Report, events: &[Event]) {
    let mut by_stage: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut extract: BTreeMap<(String, u32), f64> = BTreeMap::new();
    for e in events {
        by_stage.entry(stage_name(&e.stage)).or_default().push(e.ms);
        match e.stage {
            Stage::Extract => {
                extract.insert((e.doc.clone(), e.surface), e.ms);
            }
            Stage::Open => {
                let pages = e.note.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0);
                r.doc_costs.push(DocCost { doc: e.doc.clone(), pages, open_ms: e.ms });
            }
            _ => {}
        }
    }
    let action: BTreeMap<(String, u32), String> = r.records.iter().map(|x| ((x.doc.clone(), x.surface), format!("{:?}", x.action))).collect();
    let mut by_route: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for e in events.iter().filter(|e| e.stage == Stage::Surface) {
        let key = (e.doc.clone(), e.surface);
        let a = action.get(&key).cloned().unwrap_or_default();
        by_route.entry(a.clone()).or_default().push(e.ms);
        r.page_costs.push(PageCost { doc: e.doc.clone(), surface: e.surface, action: a, extract_ms: extract.get(&key).copied().unwrap_or(0.0), surface_ms: e.ms });
    }
    r.page_costs.sort_by(|a, b| (&a.doc, a.surface).cmp(&(&b.doc, b.surface)));
    r.records.sort_by(|a, b| (&a.doc, a.surface).cmp(&(&b.doc, b.surface)));
    r.stages = by_stage.into_iter().map(|(k, v)| (k, Dist::of(v))).collect();
    r.routes = by_route.into_iter().map(|(k, v)| (k, Dist::of(v))).collect();
}

fn score(items: &[Item], texts: &BTreeMap<(String, u32), String>) -> Option<TruthScore> {
    let mut s = TruthScore::default();
    let mut cers = Vec::new();
    for it in items {
        let Some(truth) = &it.truth else { continue };
        let mut d = DocScore::default();
        let pages: Vec<&str> = truth.split("\n\u{c}\n").collect();
        let mut doc_cer = Vec::new();
        for (i, t) in pages.iter().enumerate() {
            let got = texts.get(&(it.name.clone(), i as u32)).map_or("", String::as_str);
            let c = synth::cer(t, got);
            let (found, expected) = synth::amount_recall(t, got);
            doc_cer.push(c);
            cers.push(c);
            d.amounts_found += found;
            d.amounts_expected += expected;
        }
        d.cer = doc_cer.iter().sum::<f64>() / doc_cer.len().max(1) as f64;
        s.amounts_found += d.amounts_found;
        s.amounts_expected += d.amounts_expected;
        s.by_doc.insert(it.name.clone(), d);
    }
    if cers.is_empty() {
        return None;
    }
    s.pages = cers.len();
    s.cer_mean = cers.iter().sum::<f64>() / cers.len() as f64;
    s.cer_max = cers.iter().copied().fold(0.0, f64::max);
    Some(s)
}

/// El costo fijo de una llamada al OCR: leer una imagen en blanco, la mediana de tres.
pub fn ocr_fixed_cost(ocr: &crate::tesseract::Tesseract) -> f64 {
    let blank = crate::image::Gray { width: 64, height: 64, pixels: vec![255; 64 * 64] };
    let mut xs: Vec<f64> = (0..3)
        .map(|_| {
            let t = Instant::now();
            let _ = ocr.read(&blank);
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    xs.sort_by(f64::total_cmp);
    xs[1]
}

/// La memoria máxima que usó este proceso, en MB.
pub fn peak_memory_mb() -> f64 {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            page_fault_count: u32,
            peak_working_set: usize,
            working_set: usize,
            quota_peak_paged: usize,
            quota_paged: usize,
            quota_peak_non_paged: usize,
            quota_non_paged: usize,
            pagefile: usize,
            peak_pagefile: usize,
        }
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
        }
        let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
        // SAFETY: la estructura tiene el diseño de PROCESS_MEMORY_COUNTERS y el tamaño va en cb.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        if ok != 0 { c.peak_working_set as f64 / 1_048_576.0 } else { 0.0 }
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| s.lines().find_map(|l| l.strip_prefix("VmHWM:").and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<f64>().ok())))
            .map_or(0.0, |kb| kb / 1024.0)
    }
}

/// Una página que cambió entre dos corridas, y en qué dirección.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delta {
    pub doc: String,
    pub surface: u32,
    pub verdict: Verdict,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Better,
    Worse,
    /// Cambió el texto, pero las medidas no dicen hacia dónde.
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    pub pages: usize,
    pub unchanged: usize,
    pub better: usize,
    pub worse: usize,
    pub neutral: usize,
    /// Páginas de la referencia que la nueva corrida no tiene: una regresión.
    pub missing: usize,
    /// Páginas que la referencia no tenía (un caso nuevo del conjunto): no se juzgan.
    pub added: usize,
    pub deltas: Vec<Delta>,
    /// Tiempo de la nueva sobre la de referencia (menos de 1 es más rápida).
    pub wall_ratio: f64,
    pub stage_ratio: BTreeMap<String, f64>,
    /// Error por carácter contra la verdad, antes y después (si los dos tienen).
    pub cer: Option<(f64, f64)>,
}

/// Compara una corrida contra la de referencia, página por página.
pub fn compare(base: &Report, new: &Report) -> Comparison {
    let old: BTreeMap<(&str, u32), &Record> = base.records.iter().map(|r| ((r.doc.as_str(), r.surface), r)).collect();
    let mut c = Comparison { pages: new.records.len(), unchanged: 0, better: 0, worse: 0, neutral: 0, missing: 0, added: 0, deltas: Vec::new(), wall_ratio: new.wall_ms / base.wall_ms.max(1e-9), stage_ratio: BTreeMap::new(), cer: None };
    for r in &new.records {
        let Some(o) = old.get(&(r.doc.as_str(), r.surface)) else {
            c.added += 1;
            continue;
        };
        if o.quality.text_hash == r.quality.text_hash && o.outcome == r.outcome {
            c.unchanged += 1;
            continue;
        }
        let (verdict, detail) = judge(o, r);
        match verdict {
            Verdict::Better => c.better += 1,
            Verdict::Worse => c.worse += 1,
            Verdict::Neutral => c.neutral += 1,
        }
        c.deltas.push(Delta { doc: r.doc.clone(), surface: r.surface, verdict, detail });
    }
    let present: std::collections::BTreeSet<(&str, u32)> = new.records.iter().map(|r| (r.doc.as_str(), r.surface)).collect();
    c.missing = old.keys().filter(|k| !present.contains(*k)).count();
    for (k, v) in &new.stages {
        if let Some(b) = base.stages.get(k).filter(|b| b.mean_ms > 0.0) {
            c.stage_ratio.insert(k.clone(), v.mean_ms / b.mean_ms);
        }
    }
    if let (Some(a), Some(b)) = (&base.truth, &new.truth) {
        c.cer = Some((a.cer_mean, b.cer_mean));
    }
    c
}

/// Hacia dónde cambió una página: perder la superficie es peor; más importes legibles o más
/// cobertura del léxico, mejor; menos, peor.
fn judge(old: &Record, new: &Record) -> (Verdict, String) {
    if old.outcome == "drawn" && new.outcome != "drawn" {
        return (Verdict::Worse, format!("dejó de dibujarse: {}", new.outcome));
    }
    if old.outcome != "drawn" && new.outcome == "drawn" {
        return (Verdict::Better, "ahora se dibuja".into());
    }
    let (a, b) = (&old.quality, &new.quality);
    let amounts = b.amounts as i64 - a.amounts as i64;
    let lex = b.lexicon_ratio - a.lexicon_ratio;
    let detail = format!("importes {:+}, léxico {:+.3}, palabras {:+}, ruta {:?}→{:?}", amounts, lex, b.words as i64 - a.words as i64, old.action, new.action);
    let up = amounts > 0 || lex > 0.02;
    let down = amounts < 0 || lex < -0.02;
    let verdict = match (up, down) {
        (true, false) => Verdict::Better,
        (false, true) => Verdict::Worse,
        _ => Verdict::Neutral,
    };
    (verdict, detail)
}

/// Un punto de la curva de escala.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScalePoint {
    /// `threads` (un proceso con N hilos) o `procs` (N procesos de un hilo).
    pub kind: String,
    pub n: usize,
    pub wall_ms: f64,
    pub pages: usize,
    pub pages_per_s: f64,
    pub speedup: f64,
    pub efficiency: f64,
    /// La memoria máxima de un proceso (el que más usó).
    pub peak_mem_mb: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scaling {
    pub set: String,
    pub points: Vec<ScalePoint>,
}

impl Scaling {
    /// Completa aceleración y eficiencia contra el punto de 1 de cada tipo.
    pub fn finish(&mut self) {
        for kind in ["threads", "procs"] {
            // Un proceso de un hilo es lo mismo en los dos modos, así que alcanza con medirlo una vez.
            let base = self.points.iter().find(|p| p.kind == kind && p.n == 1).or_else(|| self.points.iter().find(|p| p.n == 1)).map(|p| p.wall_ms);
            for p in self.points.iter_mut().filter(|p| p.kind == kind) {
                p.pages_per_s = p.pages as f64 / (p.wall_ms / 1000.0).max(1e-9);
                if let Some(b) = base {
                    p.speedup = b / p.wall_ms.max(1e-9);
                    p.efficiency = p.speedup / p.n as f64;
                }
            }
        }
    }
}

/// Una muestra de carpetas del corpus: `n` carpetas elegidas con `seed` (sin las de `exclude`),
/// el PDF más reciente de cada una.
pub fn sample(corpus: &Path, n: usize, seed: u64, exclude: &[String]) -> Result<Vec<String>, String> {
    let mut dirs: Vec<String> = std::fs::read_dir(corpus).map_err(|e| format!("{}: {e}", corpus.display()))?.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    dirs.sort();
    let excluded: Vec<&str> = exclude.iter().filter_map(|p| p.split('/').next()).collect();
    dirs.retain(|d| !excluded.contains(&d.as_str()));
    let mut state = seed ^ 0xA076_1D64_78BD_642F;
    let mut out = Vec::new();
    while out.len() < n && !dirs.is_empty() {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let d = dirs.remove((state >> 33) as usize % dirs.len());
        let mut pdfs: Vec<String> = std::fs::read_dir(corpus.join(&d)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.to_lowercase().ends_with(".pdf")).collect();
        pdfs.sort();
        if let Some(last) = pdfs.pop() {
            out.push(format!("{d}/{last}"));
        }
    }
    Ok(out)
}

/// La ruta de `target` relativa a la carpeta `from` (las dos existentes).
pub fn relative(target: &Path, from: &Path) -> Option<PathBuf> {
    let (t, f) = (std::fs::canonicalize(target).ok()?, std::fs::canonicalize(from).ok()?);
    let (tc, fc): (Vec<_>, Vec<_>) = (t.components().collect(), f.components().collect());
    let common = tc.iter().zip(&fc).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..fc.len() {
        out.push("..");
    }
    for c in &tc[common..] {
        out.push(c);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distributions_and_shards() {
        let d = Dist::of(vec![5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!((d.count, d.p50_ms, d.max_ms, d.mean_ms), (5, 3.0, 5.0, 3.0));
        let s = Shard::parse("1/3").unwrap();
        assert_eq!((0..7).filter(|&i| s.takes(i)).collect::<Vec<_>>(), [1, 4]);
        assert!(Shard::parse("3/3").is_none() && Shard::parse("0/0").is_none());
        assert!((0..5).all(|i| Shard::ALL.takes(i)));
    }

    #[test]
    fn compare_judges_changed_pages_and_tells_missing_from_new_ones() {
        let rec = |doc: &str, surface: u32, amounts: usize, hash: u64| Record {
            doc: doc.into(),
            surface,
            action: crate::rules::Action::Keep,
            rule: String::new(),
            outcome: "drawn".into(),
            signals: BTreeMap::new(),
            quality: crate::runner::Quality { amounts, text_hash: hash.to_string(), ..Default::default() },
        };
        let report = |records: Vec<Record>| Report { set: String::new(), policy: String::new(), jobs: 1, wall_ms: 1.0, docs: 0, pages: records.len(), peak_mem_mb: 0.0, ocr_model: String::new(), ocr_fixed_ms: 0.0, stages: BTreeMap::new(), routes: BTreeMap::new(), page_costs: Vec::new(), doc_costs: Vec::new(), records, truth: None, failures: Vec::new() };
        let base = report(vec![rec("a", 0, 5, 1), rec("a", 1, 5, 2), rec("b", 0, 5, 3)]);
        let new = report(vec![rec("a", 0, 5, 1), rec("a", 1, 3, 9), rec("c", 0, 5, 4)]);
        let c = compare(&base, &new);
        assert_eq!((c.unchanged, c.worse, c.missing, c.added), (1, 1, 1, 1), "a p1 pierde importes, b falta, c es nueva");
    }

    #[test]
    fn manifests_have_a_root_relative_to_themselves() {
        let dir = std::env::temp_dir().join(format!("il-set-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("corpus/a")).unwrap();
        std::fs::write(dir.join("corpus/a/x.pdf"), b"%PDF-1.7").unwrap();
        std::fs::write(dir.join("corpus/a/x.truth.txt"), "hola").unwrap();
        std::fs::write(dir.join("set.txt"), "# comentario\n# root: corpus\n\na/x.pdf\n").unwrap();
        let set = load_set(&dir.join("set.txt")).unwrap();
        assert_eq!((set.len(), set[0].name.as_str(), set[0].truth.as_deref()), (1, "a/x.pdf", Some("hola")));
        assert!(set[0].path.exists());
        assert_eq!(relative(&dir.join("corpus"), &dir).unwrap(), PathBuf::from("corpus"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_that_loses_amounts_is_worse() {
        let rec = |amounts, lex, hash: &str| Record {
            doc: "a".into(),
            surface: 0,
            action: crate::rules::Action::Keep,
            rule: String::new(),
            outcome: "drawn".into(),
            signals: BTreeMap::new(),
            quality: crate::runner::Quality { amounts, lexicon_ratio: lex, text_hash: hash.into(), ..Default::default() },
        };
        assert_eq!(judge(&rec(10, 0.5, "a"), &rec(8, 0.5, "b")).0, Verdict::Worse);
        assert_eq!(judge(&rec(10, 0.5, "a"), &rec(10, 0.6, "b")).0, Verdict::Better);
        assert_eq!(judge(&rec(10, 0.5, "a"), &rec(11, 0.4, "b")).0, Verdict::Neutral);
    }
}

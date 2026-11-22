//! `instant-layer loadtest`: pedidos interactivos concurrentes contra `serve`, para validar el
//! modelo de capacidad con el servidor de verdad.
//!
//! Cada cliente sube un PDF (rotando entre los dados), espera a que terminen todas sus páginas y
//! anota cuánto tardó la primera y cuánto el documento entero. Con `--model`, compara con lo
//! que predijo `bench model` para la cantidad de workers del servidor. Con `--report` (una
//! corrida de `bench run` que tenga los mismos PDFs) y `--scaling`, predice cuánto tendría que
//! tardar esta misma carga y lo compara con lo medido.

use crate::args::Args;
use crate::http;
use instant_layer::bench::Dist;
use serde_json::Value;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

pub fn main(args: &Args) -> Result<(), String> {
    if args.pos.is_empty() {
        return Err("loadtest <pdf>... --url http://127.0.0.1:8080".into());
    }
    let addr = args.get("url").unwrap_or("http://127.0.0.1:8080").trim_start_matches("http://").trim_end_matches('/').to_string();
    let concurrency = args.usize("concurrency").unwrap_or(4).max(1);
    let requests = args.usize("requests").unwrap_or(concurrency * 2);
    let files: Vec<(String, Vec<u8>)> = args.pos.iter().map(|p| std::fs::read(p).map(|b| (p.clone(), b)).map_err(|e| format!("{p}: {e}"))).collect::<Result<_, _>>()?;
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(f64, f64, usize)>> = Mutex::new(Vec::new());
    let errors: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let start = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..concurrency {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= requests {
                        break;
                    }
                    let (name, bytes) = &files[i % files.len()];
                    let t = Instant::now();
                    let mut first = None;
                    let mut pages = 0;
                    let file = std::path::Path::new(name).file_name().map_or("x.pdf".into(), |f| f.to_string_lossy().replace(' ', "%20"));
                    let r = http::call(&addr, "POST", &format!("/api/docs?name={file}"), bytes, |line| {
                        let v: Value = serde_json::from_str(line).unwrap_or(Value::Null);
                        if v["type"] == "page" {
                            pages += 1;
                            first.get_or_insert(t.elapsed().as_secs_f64());
                        }
                    });
                    match r {
                        Ok((200, _)) => results.lock().unwrap().push((first.unwrap_or(0.0), t.elapsed().as_secs_f64(), pages)),
                        Ok((code, body)) => errors.lock().unwrap().push(format!("{name}: HTTP {code} {}", String::from_utf8_lossy(&body).chars().take(200).collect::<String>())),
                        Err(e) => errors.lock().unwrap().push(format!("{name}: {e}")),
                    }
                }
            });
        }
    });
    let wall = start.elapsed().as_secs_f64();
    let results = results.into_inner().unwrap();
    let pages: usize = results.iter().map(|r| r.2).sum();
    let total = Dist::of(results.iter().map(|r| r.1 * 1000.0).collect());
    let first = Dist::of(results.iter().map(|r| r.0 * 1000.0).collect());
    println!("{} pedidos ({} con error), concurrencia {concurrency}, {pages} páginas en {wall:.1} s: {:.2} páginas/s", results.len(), errors.lock().unwrap().len(), pages as f64 / wall.max(1e-9));
    println!("documento entero: p50 {:.1} s, p95 {:.1} s, máx {:.1} s", total.p50_ms / 1000.0, total.p95_ms / 1000.0, total.max_ms / 1000.0);
    println!("primera página:   p50 {:.1} s, p95 {:.1} s", first.p50_ms / 1000.0, first.p95_ms / 1000.0);
    for e in errors.lock().unwrap().iter().take(10) {
        println!("error: {e}");
    }
    if let Some(m) = args.get("model") {
        let model: instant_layer::bench::model::Model = serde_json::from_str(&std::fs::read_to_string(m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let workers = server_workers(&addr);
        if let Some(p) = model.interactive.iter().filter(|p| p.workers <= workers).max_by_key(|p| p.workers) {
            println!("modelo con {} workers, un pedido a la vez: p50 {:.1} s, p95 {:.1} s (con {concurrency} pedidos concurrentes se espera más)", p.workers, p.p50_s, p.p95_s);
        }
    }
    if let Some(rp) = args.get("report") {
        let report: instant_layer::bench::Report = serde_json::from_str(&std::fs::read_to_string(rp).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let scaling: Option<instant_layer::bench::Scaling> = match args.get("scaling") {
            Some(sp) => Some(serde_json::from_str(&std::fs::read_to_string(sp).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?),
            None => None,
        };
        let workers = server_workers(&addr);
        // El costo de un pedido es la suma de sus páginas medidas con un worker; el documento
        // se busca por el final de la ruta, porque el reporte guarda nombres relativos.
        let cost_of = |path: &str| -> Option<f64> {
            let path = path.replace('\\', "/");
            let doc = report.doc_costs.iter().find(|d| path.ends_with(&d.doc))?;
            Some(report.page_costs.iter().filter(|p| p.doc == doc.doc).map(|p| p.extract_ms + p.surface_ms).sum::<f64>() + doc.open_ms)
        };
        let costs: Vec<Option<f64>> = (0..requests).map(|i| cost_of(&files[i % files.len()].0)).collect();
        if costs.iter().all(Option::is_some) {
            let total: f64 = costs.iter().flatten().sum();
            let eff = instant_layer::bench::model::efficiency(scaling.as_ref(), workers);
            let predicted = total / 1000.0 / (workers as f64 * eff);
            println!("predicción con {workers} workers (eficiencia {eff:.2}): {predicted:.1} s; medido {wall:.1} s ({:+.0} %)", (wall / predicted - 1.0) * 100.0);
        } else {
            println!("predicción: algún PDF no está en {rp}");
        }
    }
    let errs = errors.into_inner().unwrap();
    if errs.is_empty() { Ok(()) } else { Err(format!("{} pedidos fallaron", errs.len())) }
}

fn server_workers(addr: &str) -> usize {
    let stats: Value = http::call(addr, "GET", "/api/stats", &[], |_| {}).ok().and_then(|(_, b)| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    stats["workers"].as_u64().unwrap_or(1) as usize
}

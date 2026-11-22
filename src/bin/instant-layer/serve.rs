//! `instant-layer serve`: el prototipo de servidor, con el visor en vivo en `/`.
//!
//! La unidad de trabajo es la página. Un pool de procesos `worker` (pdfium serializa dentro de
//! un proceso) toma páginas de dos colas:
//!
//! - **interactiva** (procesar datos: alguien sube un PDF y espera), siempre primero, con las
//!   páginas de un documento repartidas entre todos los workers y devueltas a medida que
//!   terminan;
//! - **lote** (vender datos: un corpus entero), de a una página por trabajo en ronda, para que un
//!   lote grande no tape a otro.
//!
//! API (JSON salvo que se diga):
//!
//! ```text
//! GET  /                                  el visor
//! GET  /events                            eventos del servidor (text/event-stream)
//! GET  /api/stats                         colas, ritmo, latencias
//! GET  /api/policy                        la política en uso
//! GET  /api/docs                          documentos
//! GET  /api/docs/{id}                     un documento con el registro de cada página
//! GET  /api/docs/{id}/pages/{n}           superficie (traza incluida) y registro de la página n (desde 0)
//! GET  /api/docs/{id}/pages/{n}/overlay.png[?dpi=80]
//! POST /api/docs?name=x.pdf[&priority=batch][&stream=0]   cuerpo: el PDF; con stream, eventos por página
//! POST /api/batch                         cuerpo: {"paths": ["carpeta", "a.pdf"]} del lado del servidor
//! POST /api/lab                           cuerpo: una política; qué páginas cambiarían de ruta
//! ```

use crate::args::Args;
use crate::http::{self, Request};
use crate::worker::{Done, Task};
use instant_layer::bench::Dist;
use instant_layer::ir::{Outcome, Surface};
use instant_layer::pdf::{Doc, Pdfium};
use instant_layer::rules::Policy;
use instant_layer::runner::{self, Engine, Record};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

const VIEWER: &str = include_str!("viewer.html");
const MAX_UPLOAD: usize = 512 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Priority {
    Interactive,
    Batch,
}

struct DocEntry {
    id: String,
    name: String,
    path: PathBuf,
    pages: u32,
    priority: Priority,
    job: String,
    submitted: Instant,
    surfaces: Vec<Option<Surface>>,
    records: Vec<Option<Record>>,
    done: u32,
    first_page_ms: Option<f64>,
    total_ms: Option<f64>,
}

impl DocEntry {
    fn summary(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "pages": self.pages, "done": self.done,
            "priority": self.priority, "job": self.job,
            "first_page_ms": self.first_page_ms, "total_ms": self.total_ms,
            "routes": self.records.iter().map(|r| r.as_ref().map(route_label)).collect::<Vec<_>>(),
        })
    }
}

fn route_label(r: &Record) -> String {
    if r.outcome != "drawn" { format!("missing:{}", r.outcome) } else { format!("{:?}", r.action) }
}

#[derive(Default)]
struct Queues {
    /// La primera página de cada pedido interactivo, que pasa antes que todo: así cada pedido
    /// empieza a recibir páginas enseguida aunque haya otros esperando.
    first: VecDeque<(usize, u32)>,
    /// El resto de las páginas interactivas, en orden de llegada.
    interactive: VecDeque<(usize, u32)>,
    /// Trabajos de lote en ronda: se toma una página del primero y vuelve al final.
    batch: VecDeque<(String, VecDeque<(usize, u32)>)>,
}

impl Queues {
    fn pop(&mut self) -> Option<(usize, u32)> {
        if let Some(t) = self.first.pop_front().or_else(|| self.interactive.pop_front()) {
            return Some(t);
        }
        let (job, mut tasks) = self.batch.pop_front()?;
        let t = tasks.pop_front();
        if !tasks.is_empty() {
            self.batch.push_back((job, tasks));
        }
        t
    }

    fn batch_len(&self) -> usize {
        self.batch.iter().map(|(_, t)| t.len()).sum()
    }
}

struct State {
    docs: Mutex<Vec<DocEntry>>,
    queues: Mutex<Queues>,
    ready: Condvar,
    subs: Mutex<Vec<Sender<String>>>,
    policy_text: String,
    workers: usize,
    started: Instant,
    pages_done: Mutex<Vec<(Instant, String, f64)>>,
    tmp: PathBuf,
    jobs: Mutex<usize>,
}

impl State {
    fn publish(&self, v: &Value) {
        let msg = v.to_string();
        self.subs.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| s.send(msg.clone()).is_ok());
    }

    fn subscribe(&self) -> std::sync::mpsc::Receiver<String> {
        let (tx, rx) = channel();
        self.subs.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
        rx
    }

    fn next(&self) -> (usize, u32) {
        let mut q = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(t) = q.pop() {
                return t;
            }
            q = self.ready.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn add(&self, name: String, path: PathBuf, pages: u32, priority: Priority, job: String) -> (usize, String) {
        let mut docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        let idx = docs.len();
        let id = format!("d{idx}");
        let entry = DocEntry { id: id.clone(), name, path, pages, priority, job: job.clone(), submitted: Instant::now(), surfaces: vec![None; pages as usize], records: vec![None; pages as usize], done: 0, first_page_ms: None, total_ms: None };
        self.publish(&json!({"type": "doc", "doc": entry.summary()}));
        docs.push(entry);
        drop(docs);
        let mut q = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        let tasks: VecDeque<(usize, u32)> = (0..pages).map(|p| (idx, p)).collect();
        match priority {
            Priority::Interactive => {
                let mut tasks = tasks;
                q.first.extend(tasks.pop_front());
                q.interactive.extend(tasks);
            }
            Priority::Batch => match q.batch.iter_mut().find(|(j, _)| *j == job) {
                Some((_, t)) => t.extend(tasks),
                None => q.batch.push_back((job, tasks)),
            },
        }
        drop(q);
        self.ready.notify_all();
        (idx, id)
    }

    fn complete(&self, idx: usize, page: u32, done: Done, worker: usize) {
        let surface_ms = done.events.iter().find(|e| e.stage == instant_layer::events::Stage::Surface).map_or(0.0, |e| e.ms);
        for e in &done.events {
            self.publish(&json!({"type": "stage", "event": e, "worker": worker}));
        }
        let label = route_label(&done.record);
        let mut docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        let d = &mut docs[idx];
        d.surfaces[page as usize] = Some(done.surface);
        d.records[page as usize] = Some(done.record.clone());
        d.done += 1;
        let elapsed = d.submitted.elapsed().as_secs_f64() * 1000.0;
        d.first_page_ms.get_or_insert(elapsed);
        let finished = d.done == d.pages;
        if finished {
            d.total_ms = Some(elapsed);
        }
        let id = d.id.clone();
        drop(docs);
        self.pages_done.lock().unwrap_or_else(|e| e.into_inner()).push((Instant::now(), label.clone(), surface_ms));
        self.publish(&json!({"type": "page", "doc": id, "page": page, "route": label, "rule": done.record.rule, "ms": surface_ms, "worker": worker}));
        if finished {
            self.publish(&json!({"type": "done", "doc": id, "total_ms": elapsed}));
        }
    }

    fn stats(&self) -> Value {
        let docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        let lat = |p: Priority, first: bool| Dist::of(docs.iter().filter(|d| d.priority == p).filter_map(|d| if first { d.first_page_ms } else { d.total_ms }).collect());
        let (inter_total, inter_first, batch_total) = (lat(Priority::Interactive, false), lat(Priority::Interactive, true), lat(Priority::Batch, false));
        let pending: u32 = docs.iter().map(|d| d.pages - d.done).sum();
        drop(docs);
        let q = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        let (qi, qb) = (q.first.len() + q.interactive.len(), q.batch_len());
        drop(q);
        let done = self.pages_done.lock().unwrap_or_else(|e| e.into_inner());
        let recent = done.iter().filter(|(t, _, _)| t.elapsed().as_secs_f64() < 60.0).count();
        let mut routes: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for (_, r, ms) in done.iter() {
            routes.entry(r.clone()).or_default().push(*ms);
        }
        let uptime = self.started.elapsed().as_secs_f64();
        json!({
            "uptime_s": uptime, "workers": self.workers,
            "queue_interactive": qi, "queue_batch": qb, "in_flight": (pending as usize).saturating_sub(qi + qb),
            "pages_done": done.len(), "pages_per_s_last_minute": recent as f64 / uptime.clamp(1e-9, 60.0),
            "interactive_latency": inter_total, "interactive_first_page": inter_first, "batch_doc_latency": batch_total,
            "routes": routes.into_iter().map(|(k, v)| (k, Dist::of(v))).collect::<BTreeMap<_, _>>(),
        })
    }
}

pub fn main(args: &Args) -> Result<(), String> {
    let port = args.usize("port").unwrap_or(8080);
    let workers = args.usize("workers").unwrap_or_else(instant_layer::helpers::default_jobs).max(1);
    let policy_path = args.get("policy").map(PathBuf::from);
    let (policy, _) = Engine::load_policy(policy_path.as_deref())?;
    let policy_text = match &policy_path {
        Some(p) => std::fs::read_to_string(p).map_err(|e| e.to_string())?,
        None => serde_json::to_string_pretty(&policy).map_err(|e| e.to_string())?,
    };
    // pdfium del proceso servidor: solo cuenta páginas y dibuja overlays; leer es de los workers.
    let pdfium: &'static Pdfium = Box::leak(Box::new(Pdfium::load().map_err(|e| e.detail)?));
    let tmp = std::env::temp_dir().join(format!("instant-layer-serve-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let state = Arc::new(State {
        docs: Mutex::new(Vec::new()),
        queues: Mutex::new(Queues::default()),
        ready: Condvar::new(),
        subs: Mutex::new(Vec::new()),
        policy_text,
        workers,
        started: Instant::now(),
        pages_done: Mutex::new(Vec::new()),
        tmp,
        jobs: Mutex::new(0),
    });
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // Lo que configura la lectura viaja a cada worker.
    let mut worker_args: Vec<String> = Vec::new();
    if let Some(p) = &policy_path {
        worker_args.extend(["--policy".into(), p.display().to_string()]);
    }
    if let Some(d) = args.get("ocr-dpi") {
        worker_args.extend(["--ocr-dpi".into(), d.to_string()]);
    }
    if args.has("denoise") {
        worker_args.push("--denoise".into());
        worker_args.extend(args.get("denoise").map(String::from));
    }
    for k in 0..workers {
        let (state, exe, worker_args) = (state.clone(), exe.clone(), worker_args.clone());
        std::thread::spawn(move || dispatch(k, &state, &exe, &worker_args));
    }
    if !args.all("batch").is_empty() {
        let paths = args.all("batch").to_vec();
        let state = state.clone();
        std::thread::spawn(move || submit_batch(&state, pdfium, &paths));
    }
    let listener = TcpListener::bind(("127.0.0.1", port as u16)).map_err(|e| format!("puerto {port}: {e}"))?;
    eprintln!("instant-layer serve: http://127.0.0.1:{port}  ({workers} workers, política {})", policy_path.as_ref().map_or("genérica".into(), |p| p.display().to_string()));
    for stream in listener.incoming().flatten() {
        let state = state.clone();
        std::thread::spawn(move || handle(&state, pdfium, stream));
    }
    Ok(())
}

/// Un worker: su proceso y el hilo que le pasa páginas. Si el proceso muere, la página queda
/// como falla de estrategia y se lanza otro.
fn dispatch(k: usize, state: &State, exe: &Path, worker_args: &[String]) {
    loop {
        let mut cmd = Command::new(exe);
        cmd.arg("worker").args(worker_args);
        let Ok(mut child) = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
            eprintln!("worker {k}: no se pudo lanzar");
            return;
        };
        let mut stdin = child.stdin.take().expect("piped");
        let mut stdout = BufReader::new(child.stdout.take().expect("piped"));
        loop {
            let (idx, page) = state.next();
            let task = {
                let docs = state.docs.lock().unwrap_or_else(|e| e.into_inner());
                Task { path: docs[idx].path.clone(), name: docs[idx].name.clone(), page }
            };
            let mut line = serde_json::to_string(&task).expect("serializable");
            line.push('\n');
            let mut reply = String::new();
            let ok = stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush()).is_ok() && stdout.read_line(&mut reply).is_ok_and(|n| n > 0);
            match serde_json::from_str::<Done>(&reply).ok().filter(|_| ok) {
                Some(done) => state.complete(idx, page, done, k),
                None => {
                    let f = instant_layer::ir::Failure::new(instant_layer::ir::Reason::StrategyFailed, "el worker se cayó");
                    let record = Record { doc: task.name, surface: page, action: instant_layer::rules::Action::Keep, rule: f.detail.clone(), outcome: "StrategyFailed".into(), signals: Default::default(), quality: Default::default() };
                    state.complete(idx, page, Done { surface: Surface::missing(page, f, vec![]), record, events: vec![] }, k);
                    let _ = child.kill();
                    break;
                }
            }
        }
    }
}

fn page_count(pdfium: &Pdfium, path: &Path) -> Result<u32, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Doc::open(pdfium, &bytes).map(|d| d.pages()).map_err(|f| f.to_string())
}

fn submit_batch(state: &State, pdfium: &Pdfium, paths: &[String]) -> Value {
    let job = {
        let mut j = state.jobs.lock().unwrap_or_else(|e| e.into_inner());
        *j += 1;
        format!("lote-{j}")
    };
    let mut files = Vec::new();
    for p in paths {
        crate::walk(Path::new(p), &mut files);
    }
    let mut queued = 0;
    let mut skipped = Vec::new();
    for f in files.into_iter().filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))) {
        match page_count(pdfium, &f) {
            Ok(n) if n > 0 => {
                state.add(f.display().to_string(), f, n, Priority::Batch, job.clone());
                queued += 1;
            }
            Ok(_) => skipped.push(format!("{}: sin páginas", f.display())),
            Err(e) => skipped.push(format!("{}: {e}", f.display())),
        }
    }
    json!({"job": job, "queued": queued, "skipped": skipped})
}

fn handle(state: &State, pdfium: &Pdfium, mut stream: TcpStream) {
    let req = match http::read_request(&mut stream, MAX_UPLOAD) {
        Ok(r) => r,
        Err(e) => return http::json(&mut stream, 400, &json!({"error": e})),
    };
    let parts: Vec<&str> = req.path.trim_matches('/').split('/').collect();
    match (req.method.as_str(), parts.as_slice()) {
        ("GET", [""]) => http::respond(&mut stream, 200, "text/html; charset=utf-8", VIEWER.as_bytes()),
        ("GET", ["events"]) => events(state, &mut stream),
        ("GET", ["api", "stats"]) => http::json(&mut stream, 200, &state.stats()),
        ("GET", ["api", "policy"]) => http::respond(&mut stream, 200, "application/json; charset=utf-8", state.policy_text.as_bytes()),
        ("GET", ["api", "docs"]) => {
            let docs = state.docs.lock().unwrap_or_else(|e| e.into_inner());
            http::json(&mut stream, 200, &docs.iter().map(DocEntry::summary).collect::<Vec<_>>());
        }
        ("GET", ["api", "docs", id]) => with_doc(state, id, &mut stream, |d, s| http::json(s, 200, &json!({"doc": d.summary(), "records": d.records}))),
        ("GET", ["api", "docs", id, "pages", n]) => {
            let n: usize = n.parse().unwrap_or(usize::MAX);
            with_doc(state, id, &mut stream, |d, s| match (d.surfaces.get(n), d.records.get(n)) {
                (Some(surface), Some(record)) => http::json(s, 200, &json!({"surface": surface, "record": record})),
                _ => http::json(s, 404, &json!({"error": "no existe esa página"})),
            })
        }
        ("GET", ["api", "docs", id, "pages", n, "overlay.png"]) => overlay(state, pdfium, id, n, &req, &mut stream),
        ("POST", ["api", "docs"]) => upload(state, pdfium, req, &mut stream),
        ("POST", ["api", "batch"]) => {
            let paths: Vec<String> = serde_json::from_slice::<Value>(&req.body).ok().and_then(|v| v.get("paths").and_then(|p| serde_json::from_value(p.clone()).ok())).unwrap_or_default();
            if paths.is_empty() {
                return http::json(&mut stream, 400, &json!({"error": "cuerpo: {\"paths\": [...]}"}));
            }
            http::json(&mut stream, 201, &submit_batch(state, pdfium, &paths));
        }
        ("POST", ["api", "lab"]) => match serde_json::from_slice::<Policy>(&req.body) {
            Ok(policy) => {
                let docs = state.docs.lock().unwrap_or_else(|e| e.into_inner());
                let mut records = Vec::new();
                let mut ids = BTreeMap::new();
                for d in docs.iter() {
                    ids.insert(d.name.clone(), d.id.clone());
                    records.extend(d.records.iter().flatten().cloned());
                }
                drop(docs);
                let changes: Vec<Value> = runner::lab(&policy, &records).into_iter().map(|c| json!({"id": ids.get(&c.doc), "change": c})).collect();
                http::json(&mut stream, 200, &json!({"pages": records.len(), "changes": changes}));
            }
            Err(e) => http::json(&mut stream, 400, &json!({"error": format!("política inválida: {e}")})),
        },
        _ => http::json(&mut stream, 404, &json!({"error": "ruta desconocida"})),
    }
}

fn with_doc(state: &State, id: &str, stream: &mut TcpStream, f: impl FnOnce(&DocEntry, &mut TcpStream)) {
    let docs = state.docs.lock().unwrap_or_else(|e| e.into_inner());
    match docs.iter().find(|d| d.id == id) {
        Some(d) => f(d, stream),
        None => http::json(stream, 404, &json!({"error": "documento desconocido"})),
    }
}

/// Eventos del servidor, todos: lo que mira el visor.
fn events(state: &State, stream: &mut TcpStream) {
    let rx = state.subscribe();
    if !http::start_sse(stream) || !http::sse(stream, &json!({"type": "hello", "stats": state.stats()}).to_string()) {
        return;
    }
    for msg in rx {
        if !http::sse(stream, &msg) {
            return;
        }
    }
}

fn upload(state: &State, pdfium: &Pdfium, req: Request, stream: &mut TcpStream) {
    if req.body.is_empty() {
        return http::json(stream, 400, &json!({"error": "el cuerpo tiene que ser el PDF"}));
    }
    let priority = if req.query.get("priority").map(String::as_str) == Some("batch") { Priority::Batch } else { Priority::Interactive };
    let name = req.query.get("name").cloned().unwrap_or_else(|| "documento.pdf".into());
    // Un número propio por subida: con `docs.len()` dos subidas simultáneas escribían el mismo
    // archivo antes de registrarse, y se pisaban.
    static UPLOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = UPLOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = state.tmp.join(format!("subida-{n}.pdf"));
    if let Err(e) = std::fs::write(&path, &req.body) {
        return http::json(stream, 500, &json!({"error": e.to_string()}));
    }
    let pages = match page_count(pdfium, &path) {
        Ok(p) if p > 0 => p,
        Ok(_) => return http::json(stream, 400, &json!({"error": "el PDF no tiene páginas"})),
        Err(e) => return http::json(stream, 400, &json!({"error": e})),
    };
    let job = if priority == Priority::Batch { "subidos".to_string() } else { String::new() };
    let stream_it = req.query.get("stream").map(String::as_str) != Some("0");
    if stream_it {
        // events_for revisa el estado después de suscribirse: no se pierde ninguna página.
        let (idx, id) = state.add(name, path, pages, priority, job);
        events_for(state, stream, idx, id, pages);
    } else {
        let (_, id) = state.add(name, path, pages, priority, job);
        http::json(stream, 201, &json!({"id": id, "pages": pages}));
    }
}

/// La respuesta de una subida interactiva: un evento con el id y después cada página a medida
/// que termina. Si alguna terminó antes de suscribirse, sale primero.
fn events_for(state: &State, stream: &mut TcpStream, idx: usize, id: String, pages: u32) {
    let rx = state.subscribe();
    if !http::start_sse(stream) || !http::sse(stream, &json!({"type": "accepted", "doc": id, "pages": pages}).to_string()) {
        return;
    }
    let mut sent = vec![false; pages as usize];
    let send_ready = |stream: &mut TcpStream, sent: &mut Vec<bool>| -> Option<bool> {
        let docs = state.docs.lock().unwrap_or_else(|e| e.into_inner());
        let d = &docs[idx];
        for (p, done) in sent.iter_mut().enumerate() {
            if !*done
                && let (Some(s), Some(r)) = (&d.surfaces[p], &d.records[p])
            {
                *done = true;
                if !http::sse(stream, &json!({"type": "page", "page": p, "route": route_label(r), "surface": s, "record": r}).to_string()) {
                    return None;
                }
            }
        }
        Some(d.done == d.pages)
    };
    loop {
        match send_ready(stream, &mut sent) {
            None => return,
            Some(true) => {
                let total = state.docs.lock().unwrap_or_else(|e| e.into_inner())[idx].total_ms;
                http::sse(stream, &json!({"type": "done", "doc": id, "total_ms": total}).to_string());
                return;
            }
            Some(false) => {
                if rx.recv().is_err() {
                    return;
                }
            }
        }
    }
}

fn overlay(state: &State, pdfium: &Pdfium, id: &str, n: &str, req: &Request, stream: &mut TcpStream) {
    let dpi: u32 = req.query.get("dpi").and_then(|d| d.parse().ok()).unwrap_or(80).clamp(30, 300);
    let page: usize = n.parse().unwrap_or(usize::MAX);
    let found = {
        let docs = state.docs.lock().unwrap_or_else(|e| e.into_inner());
        docs.iter().find(|d| d.id == id).and_then(|d| Some((d.path.clone(), d.surfaces.get(page)?.clone())))
    };
    let Some((path, surface)) = found else { return http::json(stream, 404, &json!({"error": "no existe esa página"})) };
    let rendered = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| Doc::open(pdfium, &b).map_err(|f| f.to_string())).and_then(|d| d.render(page as u32, dpi).map_err(|f| f.to_string()));
    match rendered {
        Ok(img) => {
            let png = match surface.map(|s| s.outcome) {
                Some(Outcome::Drawn { normal }) => instant_layer::debug::overlay(&img, &normal, dpi).to_png(),
                _ => instant_layer::debug::Rgb::from_gray(&img).to_png(),
            };
            http::respond(stream, 200, "image/png", &png);
        }
        Err(e) => http::json(stream, 500, &json!({"error": e})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_pages_go_first_then_interactive_then_batch_in_rounds() {
        let mut q = Queues::default();
        q.batch.push_back(("a".into(), VecDeque::from([(9, 0), (9, 1)])));
        q.batch.push_back(("b".into(), VecDeque::from([(8, 0)])));
        for doc in [1, 2] {
            let mut t: VecDeque<(usize, u32)> = (0..3).map(|p| (doc, p)).collect();
            q.first.extend(t.pop_front());
            q.interactive.extend(t);
        }
        let order: Vec<(usize, u32)> = std::iter::from_fn(|| q.pop()).collect();
        assert_eq!(order, [(1, 0), (2, 0), (1, 1), (1, 2), (2, 1), (2, 2), (9, 0), (8, 0), (9, 1)]);
    }
}

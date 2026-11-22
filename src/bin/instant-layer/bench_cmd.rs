//! `instant-layer bench`: sintético, muestra, corrida, comparación, escala y modelo.

use crate::args::Args;
use crate::{Setup, events_sink};
use instant_layer::bench::{self, Report, ScalePoint, Scaling, model, synth};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub fn main(args: &Args) -> Result<(), String> {
    let sub = args.pos.first().map(String::as_str).ok_or("bench (synth | sample | run | compare | scaling | model)")?;
    let rest = &args.pos[1..];
    match sub {
        "synth" => synth_cmd(args, rest),
        "sample" => sample_cmd(args, rest),
        "run" => run_cmd(args, rest),
        "compare" => compare_cmd(rest),
        "scaling" => scaling_cmd(args, rest),
        "model" => model_cmd(args, rest),
        other => Err(format!("bench {other}: desconocido")),
    }
}

fn write_json<T: serde::Serialize>(path: Option<&str>, value: &T) -> Result<(), String> {
    let json = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    match path {
        Some(p) => {
            if let Some(dir) = Path::new(p).parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(p, json).map_err(|e| format!("{p}: {e}"))
        }
        None => {
            println!("{json}");
            Ok(())
        }
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?).map_err(|e| format!("{path}: {e}"))
}

fn synth_cmd(args: &Args, rest: &[String]) -> Result<(), String> {
    let dir = rest.first().ok_or("bench synth <carpeta>")?;
    let setup = Setup::new(args)?;
    let files = synth::generate(Path::new(dir), &setup.pdfium, args.usize("pages").unwrap_or(2), args.usize("seed").unwrap_or(1) as u64)?;
    eprintln!("{} casos en {dir}: {}", files.len(), files.join(", "));
    Ok(())
}

fn sample_cmd(args: &Args, rest: &[String]) -> Result<(), String> {
    let corpus = PathBuf::from(rest.first().ok_or("bench sample <corpus> --out <manifiesto>")?);
    let out = PathBuf::from(args.get("out").ok_or("falta --out")?);
    let exclude = match args.get("exclude") {
        Some(m) => bench::load_set(Path::new(m))?.into_iter().map(|i| i.name).collect(),
        None => Vec::new(),
    };
    let n = args.usize("n").unwrap_or(15);
    let seed = args.usize("seed").unwrap_or(1) as u64;
    let picked = bench::sample(&corpus, n, seed, &exclude)?;
    let dir = out.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let root = bench::relative(&corpus, dir).ok_or("no se pudo calcular la raíz relativa")?;
    let mut text = format!("# {n} carpetas del corpus, semilla {seed}{}: el PDF más reciente de cada una.\n# root: {}\n", if exclude.is_empty() { String::new() } else { format!(", sin las de {}", args.get("exclude").unwrap_or("")) }, root.display().to_string().replace('\\', "/"));
    for p in &picked {
        text += p;
        text += "\n";
    }
    std::fs::write(&out, text).map_err(|e| e.to_string())?;
    eprintln!("{} PDFs en {}", picked.len(), out.display());
    Ok(())
}

fn run_cmd(args: &Args, rest: &[String]) -> Result<(), String> {
    let set = rest.first().ok_or("bench run <conjunto>")?;
    let items = bench::load_set(Path::new(set))?;
    let shard = match args.get("shard") {
        Some(s) => bench::Shard::parse(s).ok_or("--shard k/n, con k < n")?,
        None => bench::Shard::ALL,
    };
    let setup = Setup::new(args)?;
    let engine = setup.engine()?;
    let jobs = args.usize("jobs").unwrap_or(1);
    let sink = events_sink(args)?;
    let report = bench::run(&engine, &items, jobs, shard, set, &setup.policy_name(), sink.as_ref());
    if !args.has("quiet") {
        eprintln!("{}", summary(&report));
    }
    write_json(args.get("out"), &report)
}

/// El reporte en pocas líneas.
pub fn summary(r: &Report) -> String {
    let mut s = format!("{} docs, {} páginas en {:.1} s con {} hilos ({:.2} páginas/s), memoria máx. {:.0} MB\n", r.docs, r.pages, r.wall_ms / 1000.0, r.jobs, r.pages as f64 / (r.wall_ms / 1000.0).max(1e-9), r.peak_mem_mb);
    s += &format!("OCR: {} (costo fijo por llamada {:.0} ms)\n", r.ocr_model, r.ocr_fixed_ms);
    s += "etapa         n     total s   media ms    p50 ms    p95 ms\n";
    for (k, d) in &r.stages {
        s += &format!("{k:<10} {:>4} {:>11.1} {:>10.1} {:>9.1} {:>9.1}\n", d.count, d.total_ms / 1000.0, d.mean_ms, d.p50_ms, d.p95_ms);
    }
    s += "ruta          páginas   media ms    p95 ms\n";
    for (k, d) in &r.routes {
        s += &format!("{k:<12} {:>8} {:>10.0} {:>9.0}\n", d.count, d.mean_ms, d.p95_ms);
    }
    if let Some(t) = &r.truth {
        s += &format!("verdad: {} páginas, error por carácter {:.2}% (peor {:.2}%), importes {}/{}\n", t.pages, t.cer_mean * 100.0, t.cer_max * 100.0, t.amounts_found, t.amounts_expected);
        for (doc, d) in &t.by_doc {
            s += &format!("  {doc:<28} CER {:>6.2}%  importes {}/{}\n", d.cer * 100.0, d.amounts_found, d.amounts_expected);
        }
    }
    for f in &r.failures {
        s += &format!("falla: {f}\n");
    }
    s
}

fn compare_cmd(rest: &[String]) -> Result<(), String> {
    let [base, new] = rest else { return Err("bench compare <referencia.json> <nuevo.json>".into()) };
    let (b, n): (Report, Report) = (read_json(base)?, read_json(new)?);
    let c = bench::compare(&b, &n);
    for d in &c.deltas {
        println!("{:?} {} p{}: {}", d.verdict, d.doc, d.surface + 1, d.detail);
    }
    println!("{} páginas: {} iguales, {} mejoran, {} empeoran, {} cambian sin dirección, {} faltan, {} nuevas", c.pages, c.unchanged, c.better, c.worse, c.neutral, c.missing, c.added);
    println!("tiempo: {:.2}× la referencia", c.wall_ratio);
    for (k, v) in &c.stage_ratio {
        println!("  {k:<10} {v:.2}×");
    }
    if let Some((a, b)) = c.cer {
        println!("error por carácter contra la verdad: {:.2}% → {:.2}%", a * 100.0, b * 100.0);
    }
    if c.worse > 0 || c.missing > 0 {
        return Err(format!("{} páginas empeoran y {} faltan", c.worse, c.missing));
    }
    Ok(())
}

/// La curva de escala: el mismo conjunto con N hilos en un proceso y con N procesos de un hilo
/// (cada uno con su parte), que es como escalaría un servidor con pdfium.
fn scaling_cmd(args: &Args, rest: &[String]) -> Result<(), String> {
    let set = rest.first().ok_or("bench scaling <conjunto>")?;
    let mut scaling = Scaling { set: set.clone(), points: Vec::new() };
    let tmp = std::env::temp_dir().join(format!("il-scaling-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let policy: Vec<String> = args.get("policy").map(|p| vec!["--policy".to_string(), p.to_string()]).unwrap_or_default();
    let spawn = |extra: Vec<String>, out: &Path| {
        std::process::Command::new(&exe).args(["bench", "run", set]).args(&policy).args(extra).args(["--quiet", "--out"]).arg(out).stderr(std::process::Stdio::null()).spawn()
    };
    for &n in &args.list("threads", &[1, 2, 4, 8]) {
        let out = tmp.join(format!("t{n}.json"));
        let t = Instant::now();
        spawn(vec!["--jobs".into(), n.to_string()], &out).map_err(|e| e.to_string())?.wait().map_err(|e| e.to_string())?;
        let r: Report = read_json(&out.display().to_string())?;
        scaling.points.push(ScalePoint { kind: "threads".into(), n, wall_ms: t.elapsed().as_secs_f64() * 1000.0, pages: r.pages, pages_per_s: 0.0, speedup: 0.0, efficiency: 0.0, peak_mem_mb: r.peak_mem_mb });
        eprintln!("hilos {n}: {:.1} s", t.elapsed().as_secs_f64());
    }
    for &n in &args.list("procs", &[1, 2, 4, 8]) {
        let t = Instant::now();
        let children: Vec<_> = (0..n).map(|k| spawn(vec!["--jobs".into(), "1".into(), "--shard".into(), format!("{k}/{n}")], &tmp.join(format!("p{n}-{k}.json")))).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        for mut c in children {
            c.wait().map_err(|e| e.to_string())?;
        }
        let wall_ms = t.elapsed().as_secs_f64() * 1000.0;
        let reports: Vec<Report> = (0..n).map(|k| read_json(&tmp.join(format!("p{n}-{k}.json")).display().to_string())).collect::<Result<_, _>>()?;
        scaling.points.push(ScalePoint { kind: "procs".into(), n, wall_ms, pages: reports.iter().map(|r| r.pages).sum(), pages_per_s: 0.0, speedup: 0.0, efficiency: 0.0, peak_mem_mb: reports.iter().map(|r| r.peak_mem_mb).fold(0.0, f64::max) });
        eprintln!("procesos {n}: {:.1} s", wall_ms / 1000.0);
    }
    scaling.finish();
    let _ = std::fs::remove_dir_all(&tmp);
    for p in &scaling.points {
        eprintln!("{:<8} {:>3}: {:>6.2} páginas/s, aceleración {:.2}, eficiencia {:.2}, memoria {:.0} MB", p.kind, p.n, p.pages_per_s, p.speedup, p.efficiency, p.peak_mem_mb);
    }
    write_json(args.get("out"), &scaling)
}

fn model_cmd(args: &Args, rest: &[String]) -> Result<(), String> {
    let report: Report = read_json(rest.first().ok_or("bench model <reporte.json>")?)?;
    let scaling: Option<Scaling> = args.get("scaling").map(read_json).transpose()?;
    let m = model::build(&report, scaling.as_ref());
    println!("{}", model::render(&m));
    if let Some(out) = args.get("out") {
        write_json(Some(out), &m)?;
    }
    Ok(())
}

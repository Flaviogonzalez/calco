//! Experimento: ¿hay escaneos girados que el OCR lee como basura?
//!
//! El censo encontró hojas escaneadas de costado (una tabla apaisada escaneada en vertical)
//! donde Tesseract, con `--psm 3`, devuelve texto sin sentido con confianza aceptable. Acá se
//! mide cuántas son y si detectar la orientación antes de leer lo arregla:
//!
//! 1. la lectura actual (la que guardó el engine);
//! 2. OSD de Tesseract (`--psm 0`, `osd.traineddata`): gira la imagen según lo que diga y lee;
//! 3. de control, las cuatro rotaciones, quedándose con la de más palabras del léxico.
//!
//! La calidad se mide sin verdad: proporción de palabras (de letras, 3+) que están en un
//! léxico armado con las hojas nativas de la misma muestra.
//!
//! cargo run --release -p lab --example ocr_orientacion -- <store> <ready.jsonl> [hilos] [cada]

use adapter_pdf::{PageRenderer, TesseractConfig};
use ir::{NormalSurface, SurfaceGeometry};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

fn lexical(w: &str) -> Option<String> {
    let t = w.trim_matches(|c: char| !c.is_alphanumeric());
    (t.chars().count() >= 3 && t.chars().all(char::is_alphabetic)).then(|| t.to_lowercase())
}

/// (palabras del léxico, palabras de letras) de una lista de palabras.
fn score(words: &[String], lex: &HashSet<String>) -> (usize, usize) {
    let ws: Vec<String> = words.iter().filter_map(|w| lexical(w)).collect();
    (ws.iter().filter(|w| lex.contains(*w)).count(), ws.len())
}

/// Una imagen PGM (P5) girada 90° · `quarter` en sentido horario.
fn rotate(pgm: &[u8], quarter: u32) -> Vec<u8> {
    if quarter % 4 == 0 {
        return pgm.to_vec();
    }
    let text = String::from_utf8_lossy(&pgm[..32.min(pgm.len())]).into_owned();
    let mut it = text.split_ascii_whitespace();
    let (_, w, h) = (it.next(), it.next().unwrap().parse::<usize>().unwrap(), it.next().unwrap().parse::<usize>().unwrap());
    let header = format!("P5\n{w} {h}\n255\n").len();
    let px = &pgm[header..];
    let (nw, nh) = if quarter % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; nw * nh];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match quarter % 4 {
                1 => (h - 1 - y, x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            out[ny * nw + nx] = px[y * w + x];
        }
    }
    let mut v = format!("P5\n{nw} {nh}\n255\n").into_bytes();
    v.extend(out);
    v
}

/// Lo que dice OSD que hay que girar (en cuartos de vuelta, horario) y su confianza.
fn osd(exe: &Path, tessdata: &Path, pgm: &[u8]) -> Option<(u32, f32)> {
    use std::io::Write;
    let mut child = Command::new(exe)
        .args(["stdin", "stdout", "--psm", "0", "--dpi", "300", "--tessdata-dir"])
        .arg(tessdata)
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let data = pgm.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&data));
    let out = child.wait_with_output().ok()?;
    let _ = writer.join();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string());
    let rotate: u32 = get("Rotate:")?.parse().ok()?;
    let conf: f32 = get("Orientation confidence:")?.parse().ok()?;
    Some((rotate / 90, conf))
}

#[derive(Default)]
struct Page {
    current: (usize, usize),
    osd: Option<(u32, f32)>,
    with_osd: (usize, usize),
    best: (u32, (usize, usize)),
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let ready = lab::ready(Path::new(&args[1]));
    let threads: usize = args.get(2).map_or(8, |a| a.parse().unwrap());
    let every: usize = args.get(3).map_or(1, |a| a.parse().unwrap());
    let drawn = lab::drawn(&store, &ready);

    // Léxico de las hojas nativas.
    let mut freq: BTreeMap<String, usize> = BTreeMap::new();
    for d in drawn.iter().filter(|d| !d.passed) {
        let n: NormalSurface = store.get_json(&d.normalized.unwrap()).unwrap();
        for w in n.lines.iter().flat_map(|l| &l.words) {
            if let Some(k) = lexical(&w.text) {
                *freq.entry(k).or_default() += 1;
            }
        }
    }
    let lex: HashSet<String> = freq.into_iter().filter(|(_, n)| *n >= 2).map(|(k, _)| k).collect();

    let lib = adapter_pdf::load_pdfium().expect("pdfium");
    let cfg = TesseractConfig::discover("spa").expect("tesseract");
    let exe = PathBuf::from(r"C:\Program Files\Tesseract-OCR\tesseract.exe");
    let osd_data = PathBuf::from(r"C:\Program Files\Tesseract-OCR\tessdata");
    let renderer = PageRenderer::new(&lib);
    let pages: Vec<_> = drawn.iter().filter(|d| d.passed).enumerate().filter(|(i, _)| i % every == 0).map(|(_, d)| d.clone()).collect();
    eprintln!("léxico {} palabras; {} hojas con OCR", lex.len(), pages.len());

    let results = Mutex::new(Vec::<(String, u32, Page)>::new());
    let started = std::time::Instant::now();
    let (tx, rx) = std::sync::mpsc::sync_channel::<(String, u32, Vec<String>, Vec<u8>)>(threads);
    let rx = Mutex::new(rx);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let (rx, results, cfg, lex, exe, osd_data) = (&rx, &results, &cfg, &lex, &exe, &osd_data);
            scope.spawn(move || loop {
                let Ok((origin, surface, current, pgm)) = rx.lock().unwrap().recv() else { return };
                let read = |img: Vec<u8>| -> Vec<String> {
                    let words = cfg.read(img).unwrap_or_default();
                    let mut g = SurfaceGeometry::new(1.0, 1.0);
                    g.glyphs = words;
                    normalize::surface(&g).lines.into_iter().flat_map(|l| l.words).map(|w| w.text).collect()
                };
                let mut p = Page { current: score(&current, lex), ..Default::default() };
                p.osd = osd(exe, osd_data, &pgm);
                // Control: las cuatro rotaciones (la 0 es la lectura actual).
                let mut best = (0, p.current);
                for q in 1..4 {
                    let s = score(&read(rotate(&pgm, q)), lex);
                    if s.0 > best.1.0 {
                        best = (q, s);
                    }
                }
                p.best = best;
                p.with_osd = match p.osd {
                    Some((0, _)) | None => p.current,
                    Some((q, _)) if q == best.0 => best.1,
                    Some((q, _)) => score(&read(rotate(&pgm, q)), lex),
                };
                results.lock().unwrap().push((origin, surface, p));
            });
        }
        for (k, d) in pages.iter().enumerate() {
            let n: NormalSurface = store.get_json(&d.normalized.unwrap()).unwrap();
            let current: Vec<String> = n.lines.iter().flat_map(|l| &l.words).map(|w| w.text.clone()).collect();
            let Ok(img) = renderer.render(d.origin, || store.get(&d.origin).map_err(|e| e.to_string()), d.surface, cfg.dpi() as f32 / 72.0) else { continue };
            let mut pgm = format!("P5\n{} {}\n255\n", img.width, img.height).into_bytes();
            pgm.extend(img.pixels.chunks_exact(3).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8));
            tx.send((d.origin.to_string(), d.surface, current, pgm)).unwrap();
            if k % 25 == 0 {
                eprintln!("  … {k} hojas, {:.0?}", started.elapsed());
            }
        }
        drop(tx);
    });
    let rs = results.into_inner().unwrap();
    let rate = |(h, t): (usize, usize)| h as f64 / t.max(1) as f64;
    let sum = |f: &dyn Fn(&Page) -> (usize, usize)| rs.iter().fold((0, 0), |a, (_, _, p)| (a.0 + f(p).0, a.1 + f(p).1));
    println!("{} hojas con OCR en {:.0?}", rs.len(), started.elapsed());
    println!("palabras del léxico / palabras de letras:");
    println!("  actual                {:.4}  {:?}", rate(sum(&|p| p.current)), sum(&|p| p.current));
    println!("  con OSD               {:.4}  {:?}", rate(sum(&|p| p.with_osd)), sum(&|p| p.with_osd));
    println!("  mejor de 4 (control)  {:.4}  {:?}", rate(sum(&|p| p.best.1)), sum(&|p| p.best.1));
    let girada = |p: &Page| p.best.0 != 0 && rate(p.best.1) > rate(p.current) + 0.2;
    let n_rot = rs.iter().filter(|(_, _, p)| girada(p)).count();
    let osd_hit = rs.iter().filter(|(_, _, p)| girada(p) && p.osd.is_some_and(|(q, _)| q == p.best.0)).count();
    let osd_false = rs.iter().filter(|(_, _, p)| !girada(p) && p.osd.is_some_and(|(q, _)| q != 0)).count();
    let osd_none = rs.iter().filter(|(_, _, p)| p.osd.is_none()).count();
    println!("\nhojas giradas (otra rotación sube ≥ 0,2 la proporción del léxico): {n_rot} de {}", rs.len());
    println!("OSD acierta la rotación en {osd_hit} de esas {n_rot}; gira de más en {osd_false} hojas derechas; no responde en {osd_none}");
    let mut by_q: BTreeMap<u32, usize> = BTreeMap::new();
    for (_, _, p) in rs.iter().filter(|(_, _, p)| girada(p)) {
        *by_q.entry(p.best.0 * 90).or_default() += 1;
    }
    println!("rotación que las arregla (grados horarios): {by_q:?}");
    println!("\nlas giradas (origen, hoja, actual → mejor, OSD):");
    for (o, s, p) in rs.iter().filter(|(_, _, p)| girada(p)).take(25) {
        println!("  {}… hoja {s:>3}  {:.2} → {:.2} ({}°)  osd {:?}", &o[..16], rate(p.current), rate(p.best.1), p.best.0 * 90, p.osd);
    }
}

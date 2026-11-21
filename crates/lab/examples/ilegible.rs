//! ¿Qué hojas nativas traen texto ilegible aunque sus fuentes sí tengan Unicode? Una fuente
//! con el `ToUnicode` corrido da letras válidas pero sin sentido ("dozplctnlcwnctnlc"), y
//! `unmapped_font` no la ve. El léxico sale del propio corpus: palabras que aparecen en al
//! menos `MIN_DOCS` documentos distintos. Una hoja cuyas palabras con letras casi nunca están
//! en ese léxico es sospechosa; los nombres propios de un directorio sí aparecen junto a
//! "presidente" o "directorio", así que no bajan a cero.
//!
//! cargo run --release -p lab --example ilegible -- <store> <ready> [umbral]

use ir::NormalSurface;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const MIN_DOCS: usize = 5;

fn clave(w: &str) -> Option<String> {
    let t = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    (t.chars().count() >= 3 && t.chars().any(char::is_alphabetic)).then_some(t)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = store::Store::open(&args[0]).unwrap();
    let umbral: f64 = args.get(2).map(|s| s.parse().unwrap()).unwrap_or(0.2);
    let mut hojas = Vec::new();
    let mut docs: HashMap<String, HashSet<String>> = HashMap::new();
    for d in lab::drawn(&store, &lab::ready(Path::new(&args[1]))) {
        if d.passed {
            continue;
        }
        let n: NormalSurface = store.get_json(&d.normalized.unwrap()).unwrap();
        let crudas = n.lines.iter().map(|l| l.words.len()).sum::<usize>();
        let sin_alnum = n.lines.iter().flat_map(|l| &l.words).filter(|w| !w.text.chars().any(char::is_alphanumeric)).count();
        let ws: Vec<String> = n.lines.iter().flat_map(|l| &l.words).filter_map(|w| clave(&w.text)).collect();
        let origin = d.origin.to_string();
        for w in &ws {
            if w.chars().all(char::is_alphabetic) {
                docs.entry(w.clone()).or_default().insert(origin.clone());
            }
        }
        hojas.push((origin, d.surface, ws, crudas, sin_alnum));
    }
    // Con `TOP_K` en el entorno, solo las K palabras en más documentos: un léxico chico que se
    // podría llevar dentro del engine.
    let mut ranked: Vec<(&String, usize)> = docs.iter().filter(|(_, d)| d.len() >= MIN_DOCS).map(|(w, d)| (w, d.len())).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    if let Some(k) = std::env::var("TOP_K").ok().and_then(|k| k.parse().ok()) {
        ranked.truncate(k);
    }
    if let Ok(out) = std::env::var("DUMP_LEX") {
        let mut ws: Vec<&str> = ranked.iter().map(|(w, _)| w.as_str()).collect();
        ws.sort();
        std::fs::write(out, ws.join("
") + "
").unwrap();
    }
    // Con `LEX_FILE`, el léxico es ese archivo (una palabra por línea): para medir sobre otra
    // corrida un léxico armado con esta.
    let file = std::env::var("LEX_FILE").ok().map(|f| std::fs::read_to_string(f).unwrap()).unwrap_or_default();
    let lex: HashSet<&str> = if file.is_empty() { ranked.iter().map(|(w, _)| w.as_str()).collect() } else { file.lines().collect() };
    println!("léxico: {} palabras en ≥ {MIN_DOCS} documentos", lex.len());
    let mut hist = [0usize; 10];
    let mut sospechosas = Vec::new();
    let mut contadas = 0;
    for (o, s, ws, _, _) in &hojas {
        if ws.len() < 30 {
            continue;
        }
        contadas += 1;
        let r = ws.iter().filter(|w| lex.contains(w.as_str())).count() as f64 / ws.len() as f64;
        hist[((r * 10.0) as usize).min(9)] += 1;
        if r < umbral {
            let m: Vec<&str> = ws.iter().take(8).map(String::as_str).collect();
            sospechosas.push((r, ws.len(), o.clone(), *s, m.join(" ")));
        }
    }
    println!("{contadas} hojas nativas con ≥ 30 palabras con letras");
    for (i, n) in hist.iter().enumerate() {
        println!("  léxico {:>3}%–{:<3}%: {n}", i * 10, (i + 1) * 10);
    }
    println!("{} por debajo de {umbral}:", sospechosas.len());
    sospechosas.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (r, n, o, s, m) in &sospechosas {
        println!("  {r:.3} {n:>5} {}…/{s:<4} {m}", &o[..16]);
    }
    // Hojas de puros símbolos: muchas palabras crudas y casi ninguna con letras. El léxico no
    // las ve porque no llegan a 30 palabras con letras.
    let mut hs = [0usize; 10];
    for (_, _, _, c, z) in &hojas {
        if *c >= 50 {
            hs[((*z as f64 / *c as f64 * 10.0) as usize).min(9)] += 1;
        }
    }
    println!("hojas con ≥ 50 palabras, por fracción de palabras sin letra ni dígito:");
    for (i, n) in hs.iter().enumerate() {
        println!("  {:>3}%–{:<3}%: {n}", i * 10, (i + 1) * 10);
    }
    let mut hl = [0usize; 10];
    for (_, _, ws, c, z) in &hojas {
        if *c >= 50 && *z as f64 >= 0.3 * *c as f64 {
            hl[((ws.len() as f64 / *c as f64 * 10.0) as usize).min(9)] += 1;
        }
    }
    println!("de esas con ≥ 30 % sin letra ni dígito, por fracción de palabras con letras:");
    for (i, n) in hl.iter().enumerate() {
        println!("  {:>3}%–{:<3}%: {n}", i * 10, (i + 1) * 10);
    }
    let mut simbolos: Vec<_> = hojas.iter().filter(|(_, _, ws, c, z)| *c >= 50 && *z as f64 >= 0.3 * *c as f64 && ws.len() as f64 >= 0.05 * *c as f64 && (ws.len() as f64) < 0.25 * *c as f64).collect();
    simbolos.sort_by(|a, b| (a.2.len() * b.3).cmp(&(b.2.len() * a.3)));
    println!("{} en la franja dudosa (5 %–25 % con letras)", simbolos.len());
    for (o, s, ws, c, z) in simbolos.iter().take(12) {
        let m: Vec<&str> = ws.iter().take(8).map(String::as_str).collect();
        println!("  {:>5}/{:>5}/{:<5} {}…/{s:<4} {}", ws.len(), z, c, &o[..16], m.join(" "));
    }
}

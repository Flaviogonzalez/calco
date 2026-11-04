//! engine [--store DIR] ingest <ruta>...   guarda archivos (o carpetas, recursivo) y emite blob.stored
//! engine [--store DIR] [--jobs N] [--format F] [--profile P] run <ruta>...
//!                                         ingesta + router + adaptadores + reconstructor;
//!                                         un documento por cada uno que encuentra
//! engine [--store DIR] [--format F] show <hash>
//!                                         un documento ya guardado
//! engine [--store DIR] lineage <hash>     muestra de dónde salió un blob
//! engine [--store DIR] [--format text|json] [--profile P] debug <ruta|hash>... [--pages 3,5-7]
//!        [--probe a,b] [--without a,b] [--all] [--summary] [--visual DIR]
//!                                         qué hizo el engine con cada documento y por qué
//!                                         (sondas del crate `debugger`; `--list-probes`);
//!                                         con `--visual`, cada segmento como imagen anidada
//!                                         en DIR, con un `index.html`
//! engine [--store DIR] reindex            rearma el índice de derivados del store
//!
//! `--dry-run` usa un store temporal que se borra al terminar: corre sin dejar nada.
//! `run --debug` agrega al final, por stderr, el resumen de las sondas sobre lo procesado.
//!
//! El store por defecto es `$INSTANT_LAYER_STORE` o `./.store`; `--jobs` (por defecto, la
//! mitad de los núcleos lógicos) es la cantidad de hilos que el engine les presta a los
//! adaptadores. `--format` es `ready` (por defecto en `run`: un `document.ready` por línea,
//! con referencias al store), `json` (el documento entero, uno por línea) o `yaml`.
//! `--profile` elige con qué estrategias y criterios del juez Layout lee las hojas
//! (`estados-contables`, por defecto, o `general`); queda en el linaje de cada documento.

mod debug;
mod ingest;
mod pipeline;

use ingest::{Emitter, Format};
use ir::Hash;
use std::path::PathBuf;
use std::process::ExitCode;
use store::Store;

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let Ok(store_flag) = take_flag(&mut args, "--store") else { return usage() };
    let root = store_flag.map(PathBuf::from).or_else(|| std::env::var_os("INSTANT_LAYER_STORE").map(PathBuf::from)).unwrap_or_else(|| ".store".into());
    let jobs = match take_flag(&mut args, "--jobs") {
        // La mitad de los núcleos lógicos: el OCR satura los físicos (ver pipeline.rs).
        Ok(None) => std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1)),
        Ok(Some(n)) => match n.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => return usage(),
        },
        Err(()) => return usage(),
    };
    let Ok(format) = take_flag(&mut args, "--format") else { return usage() };
    let dry_run = take_switch(&mut args, "--dry-run");
    let profile = match take_flag(&mut args, "--profile") {
        Ok(None) => layout::Profile::NAMES[0].to_string(),
        Ok(Some(p)) if layout::Profile::NAMES.contains(&p.as_str()) => p,
        Ok(Some(p)) => {
            eprintln!("perfil desconocido: {p} (hay {})", layout::Profile::NAMES.join(", "));
            return ExitCode::FAILURE;
        }
        Err(()) => return usage(),
    };

    let opened = if dry_run { Store::temporary() } else { Store::open(&root) };
    let store = match opened {
        Ok(s) => s,
        Err(e) => {
            eprintln!("no se pudo abrir el store en {}: {e}", root.display());
            return ExitCode::FAILURE;
        }
    };
    if dry_run {
        eprintln!("--dry-run: store temporal en {}, se borra al terminar", store.root().display());
    }
    // `run` y `show` entregan documentos; `debug`, hallazgos.
    let document_format = |default| match format.as_deref() {
        None => Some(default),
        Some(f) => f.parse::<Format>().ok(),
    };

    let command = args.first().cloned();
    let result = match command.as_deref() {
        Some("ingest") if args.len() > 1 => ingest::run(&store, &args[1..]),
        Some("run") if args.len() > 1 => {
            let with_debug = take_switch(&mut args, "--debug");
            let Some(f) = document_format(Format::Ready) else { return usage() };
            pipeline::run(&store, &args[1..], jobs, f, true, &profile).and_then(|ready| {
                if with_debug {
                    let docs: Vec<Hash> = ready.iter().map(|d| d.document).collect();
                    debug::report(&store, &docs)?;
                }
                Ok(())
            })
        }
        Some("show") if args.len() == 2 => match document_format(Format::Json) {
            Some(f) => show(&store, &args[1], f),
            None => return usage(),
        },
        Some("lineage") if args.len() == 2 => lineage(&store, &args[1]),
        Some("reindex") if args.len() == 1 => store.reindex().map(|n| eprintln!("{n} linajes indexados")).map_err(Into::into),
        Some("debug") => {
            if take_switch(&mut args, "--list-probes") {
                for (name, heavy, about) in debugger::Probes::all().describe() {
                    println!("{name:<14} {}{about}", if heavy { "(pesada) " } else { "" });
                }
                return ExitCode::SUCCESS;
            }
            match debug_options(&mut args, format.as_deref()) {
                Some(opts) if args.len() > 1 => debug::resolve(&store, &args[1..], jobs, &profile).and_then(|docs| debug::run(&store, &docs, &opts)),
                _ => return usage(),
            }
        }
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn lineage(store: &Store, hash: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut h: Hash = hash.parse()?;
    // Sube por derived_from hasta los bytes originales.
    loop {
        let l = store.lineage(&h)?;
        println!("{}  {}  {}", l.entity, l.generated_by, l.provenance.as_deref().unwrap_or(""));
        match l.derived_from.first() {
            Some(p) => h = *p,
            None => return Ok(()),
        }
    }
}

fn show(store: &Store, hash: &str, format: Format) -> Result<(), Box<dyn std::error::Error>> {
    let doc: ir::Document = store.get_json(&hash.parse()?)?;
    Emitter::stdout(format).emit_document(&doc)?;
    Ok(())
}

/// Las opciones de `debug`: páginas, sondas, salida y si va solo el resumen.
fn debug_options(args: &mut Vec<String>, format: Option<&str>) -> Option<debug::Options> {
    let pages = match take_flag(args, "--pages").ok()? {
        Some(spec) => Some(debugger::parse_pages(&spec)?),
        None => None,
    };
    let only = take_flag(args, "--probe").ok()?;
    let without = take_flag(args, "--without").ok()?;
    let all = take_switch(args, "--all");
    let summary = take_switch(args, "--summary");
    let visual = take_flag(args, "--visual").ok()?.map(std::path::PathBuf::from);
    let list = |s: &str| s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>();
    let mut probes = match &only {
        Some(names) => {
            let names = list(names);
            let known = debugger::Probes::all().names();
            if let Some(bad) = names.iter().find(|n| !known.contains(&n.as_str())) {
                eprintln!("sonda desconocida: {bad} (ver `engine debug --list-probes`)");
                return None;
            }
            debugger::Probes::only(&names.iter().map(String::as_str).collect::<Vec<_>>())
        }
        None if all => debugger::Probes::all(),
        None => debugger::Probes::standard(),
    };
    for name in without.as_deref().map(list).unwrap_or_default() {
        probes = probes.without(&name);
    }
    let output = match format {
        None | Some("text") => debug::Output::Text,
        Some("json") => debug::Output::Json,
        Some(_) => return None,
    };
    Some(debug::Options { pages, probes, output, summary, visual })
}

/// Saca `--flag` (sin valor) de los argumentos; dice si estaba.
fn take_switch(args: &mut Vec<String>, flag: &str) -> bool {
    match args.iter().position(|a| a == flag) {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    }
}

/// Saca `--flag valor` de los argumentos. `Err` si la flag está sin valor.
fn take_flag(args: &mut Vec<String>, flag: &str) -> Result<Option<String>, ()> {
    let Some(i) = args.iter().position(|a| a == flag) else { return Ok(None) };
    if i + 1 >= args.len() {
        return Err(());
    }
    let v = args.remove(i + 1);
    args.remove(i);
    Ok(Some(v))
}

fn usage() -> ExitCode {
    eprintln!("uso: engine [--store DIR] [--dry-run] [--jobs N] [--format ready|json|yaml|text] [--profile estados-contables|general] (ingest <ruta>... | run [--debug] <ruta>... | show <hash> | lineage <hash> | reindex | debug [--pages P] [--probe a,b] [--without a,b] [--all] [--summary] [--visual DIR] [--list-probes] <ruta|hash>...)");
    ExitCode::from(2)
}

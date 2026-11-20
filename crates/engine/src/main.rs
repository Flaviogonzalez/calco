//! engine [--store DIR] ingest <ruta>...   guarda archivos (o carpetas, recursivo) y emite blob.stored
//! engine [--store DIR] [--jobs N] [--format F] run <ruta>...
//!                                         ingesta + router + adaptadores + normalización;
//!                                         un back.ready por cada documento que encuentra
//! engine [--store DIR] [--format F] show <hash>
//!                                         un documento normalizado ya guardado
//! engine [--store DIR] text <hash>        su texto, una línea por renglón y `\f` entre superficies
//! engine [--store DIR] lineage <hash>     muestra de dónde salió un blob
//! engine [--store DIR] reindex            rearma el índice de derivados del store
//!
//! `--dry-run` usa un store temporal que se borra al terminar: corre sin dejar nada.
//!
//! El store por defecto es `$INSTANT_LAYER_STORE` o `./.store`; `--jobs` (por defecto, la
//! mitad de los núcleos lógicos) es la cantidad de hilos que el engine les presta a los
//! adaptadores. `--format` es `ready` (por defecto en `run`: un `back.ready` por línea, con
//! referencias al store), `json` (el documento normalizado entero, uno por línea) o `yaml`.

mod ingest;
mod pipeline;

use ingest::{Emitter, Format};
use ir::{Hash, Normalized};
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
    let document_format = |default| match format.as_deref() {
        None => Some(default),
        Some(f) => f.parse::<Format>().ok(),
    };

    let command = args.first().cloned();
    let result = match command.as_deref() {
        Some("ingest") if args.len() > 1 => ingest::run(&store, &args[1..]),
        Some("run") if args.len() > 1 => {
            let Some(f) = document_format(Format::Ready) else { return usage() };
            pipeline::run(&store, &args[1..], jobs, f, true).map(|_| ())
        }
        Some("show") if args.len() == 2 => match document_format(Format::Json) {
            Some(f) => show(&store, &args[1], f),
            None => return usage(),
        },
        Some("text") if args.len() == 2 => text(&store, &args[1]),
        Some("lineage") if args.len() == 2 => lineage(&store, &args[1]),
        Some("reindex") if args.len() == 1 => store.reindex().map(|n| eprintln!("{n} linajes indexados")).map_err(Into::into),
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
    let n: Normalized = store.get_json(&hash.parse()?)?;
    Emitter::stdout(format).emit_document(&pipeline::full(store, &n)?)?;
    Ok(())
}

fn text(store: &Store, hash: &str) -> Result<(), Box<dyn std::error::Error>> {
    let n: Normalized = store.get_json(&hash.parse()?)?;
    let full = pipeline::full(store, &n)?;
    let pages: Vec<String> = full
        .surfaces
        .iter()
        .map(|s| match s {
            pipeline::FullSurface::Drawn(n) => n.text(),
            pipeline::FullSurface::Missing { .. } => String::new(),
        })
        .collect();
    println!("{}", pages.join("\n\u{c}\n"));
    Ok(())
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
    eprintln!("uso: engine [--store DIR] [--dry-run] [--jobs N] [--format ready|json|yaml] (ingest <ruta>... | run <ruta>... | show <hash> | text <hash> | lineage <hash> | reindex)");
    ExitCode::from(2)
}

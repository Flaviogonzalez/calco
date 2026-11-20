//! Ingesta local: carpeta o archivo → store → `blob.stored`. No filtra nada ni mira el
//! contenido; eso es trabajo del router y sus adaptadores.

use ir::{BlobStored, OpaqueMeta};
use std::io::Write;
use std::path::{Path, PathBuf};
use store::{Lineage, Store};

pub fn run(store: &Store, paths: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut out = Emitter::stdout(Format::Ready);
    for f in files(paths)? {
        if !out.emit(&ingest_file(store, &f)?)? {
            break;
        }
    }
    Ok(())
}

/// Archivos bajo las rutas dadas, recursivo y en orden estable.
pub fn files(paths: &[String]) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for p in paths {
        collect(Path::new(p), &mut files)?;
    }
    files.sort();
    Ok(files)
}

/// Cómo sale lo que entrega el engine por stdout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Un mensaje JSON por línea (`blob.stored`, `document.ready`): referencias al store.
    Ready,
    /// El documento normalizado entero (con sus superficies), uno por línea.
    Json,
    /// El documento normalizado entero (con sus superficies), uno por documento YAML (`---`).
    Yaml,
}

impl std::str::FromStr for Format {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        match s {
            "ready" => Ok(Format::Ready),
            "json" => Ok(Format::Json),
            "yaml" => Ok(Format::Yaml),
            _ => Err(()),
        }
    }
}

pub struct Emitter {
    out: std::io::StdoutLock<'static>,
    pub format: Format,
}

impl Emitter {
    pub fn stdout(format: Format) -> Self {
        Emitter { out: std::io::stdout().lock(), format }
    }

    /// Un mensaje, en JSON de una línea. Devuelve `false` si quien lee cortó la tubería (por
    /// ejemplo `| head`): no es un error.
    pub fn emit<T: serde::Serialize>(&mut self, msg: &T) -> std::io::Result<bool> {
        let line = serde_json::to_string(msg)?;
        self.write(&line)
    }

    /// Un documento, en el formato elegido (`Ready` lo trata como `Json`).
    pub fn emit_document<T: serde::Serialize>(&mut self, doc: &T) -> std::io::Result<bool> {
        let text = match self.format {
            Format::Ready | Format::Json => serde_json::to_string(doc)?,
            Format::Yaml => format!("---\n{}", serde_yaml_ng::to_string(doc).map_err(std::io::Error::other)?.trim_end()),
        };
        self.write(&text)
    }

    fn write(&mut self, text: &str) -> std::io::Result<bool> {
        match writeln!(self.out, "{text}") {
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(false),
            r => r.map(|_| true),
        }
    }
}

fn collect(p: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if p.is_dir() {
        for e in std::fs::read_dir(p)? {
            collect(&e?.path(), out)?;
        }
    } else {
        out.push(p.to_path_buf());
    }
    Ok(())
}

pub fn ingest_file(store: &Store, path: &Path) -> std::io::Result<BlobStored> {
    let bytes = std::fs::read(path)?;
    let provenance = std::path::absolute(path)?.to_string_lossy().into_owned();
    let blob = store.put(&bytes, |h| Lineage {
        entity: h,
        generated_by: "ingest-file".into(),
        derived_from: vec![],
        provenance: Some(provenance.clone()),
    })?;
    Ok(BlobStored {
        blob,
        size: bytes.len() as u64,
        // La extensión es lo único que "declara" un archivo local; el Contenedor no le cree.
        declared_type: path.extension().map(|e| e.to_string_lossy().to_lowercase()),
        provenance,
        meta: OpaqueMeta::new(),
        parent: None,
    })
}

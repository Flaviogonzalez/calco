//! Adaptador de zip: cada archivo de adentro vuelve al router como un blob derivado.
//!
//! Un zip con la forma de un paquete de documento (Office, OpenDocument, EPUB) es un
//! documento, no una carpeta: no se desarma. Si un adaptador de ese formato está registrado
//! antes que este, lo reclama él; si no, llega acá y queda como formato no soportado.

use broker::{Adapted, Adapter, Ctx, Output};
use ir::{BlobStored, Lineage, Reason, Unresolved};
use std::io::{Cursor, Read};
use std::path::PathBuf;

/// Límites contra zips patológicos.
const MAX_ENTRIES: usize = 10_000;
const MAX_ENTRY_BYTES: u64 = 1 << 30;

pub struct ZipAdapter {
    name: String,
}

impl ZipAdapter {
    pub fn new() -> Self {
        ZipAdapter { name: format!("adapter-zip@{}", env!("CARGO_PKG_VERSION")) }
    }

    fn unresolved(&self, input: &BlobStored, reason: &str, detail: impl Into<String>) -> Unresolved {
        Unresolved::new("adapter-zip", input.blob, Reason::Other(reason.into()), detail)
    }
}

impl Default for ZipAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl Adapter for ZipAdapter {
    fn name(&self) -> &str {
        &self.name
    }

    fn claims(&self, bytes: &[u8]) -> bool {
        bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
    }

    fn adapt(&self, input: &BlobStored, bytes: &[u8], ctx: &Ctx) -> Output<Adapted> {
        let mut archive = match zip::ZipArchive::new(Cursor::new(bytes)) {
            Ok(a) => a,
            Err(e) => return vec![Err(self.unresolved(input, "zip_unreadable", e.to_string()))],
        };
        if let Some(kind) = package_kind(&archive) {
            return vec![Err(Unresolved::new("adapter-zip", input.blob, Reason::UnsupportedFormat(kind.into()), format!("documento {kind} empaquetado como zip")))];
        }
        if archive.len() > MAX_ENTRIES {
            return vec![Err(self.unresolved(input, "zip_too_many_entries", archive.len().to_string()))];
        }
        let mut out = Vec::new();
        for i in 0..archive.len() {
            let mut entry = match archive.by_index(i) {
                Ok(e) if e.is_file() => e,
                Ok(_) => continue,
                Err(e) => {
                    out.push(Err(self.unresolved(input, "zip_entry_unreadable", format!("entrada {i}: {e}"))));
                    continue;
                }
            };
            let name = entry.name().to_string();
            if entry.size() > MAX_ENTRY_BYTES {
                out.push(Err(self.unresolved(input, "zip_entry_too_large", format!("{name}: {} bytes", entry.size()))));
                continue;
            }
            let mut data = Vec::with_capacity(entry.size() as usize);
            if let Err(e) = (&mut entry).take(MAX_ENTRY_BYTES).read_to_end(&mut data) {
                out.push(Err(self.unresolved(input, "zip_entry_unreadable", format!("{name}: {e}"))));
                continue;
            }
            let what = format!("zip {} :: {name}", input.blob);
            let stored = ctx.put(&data, |h| Lineage { entity: h, generated_by: self.name.clone(), derived_from: vec![input.blob], provenance: Some(what.clone()) });
            out.push(match stored {
                Ok(blob) => Ok(Adapted::Nested(BlobStored {
                    blob,
                    size: data.len() as u64,
                    declared_type: PathBuf::from(&name).extension().map(|e| e.to_string_lossy().to_lowercase()),
                    provenance: what,
                    meta: input.meta.clone(),
                    parent: Some(input.blob),
                })),
                Err(e) => Err(Unresolved::new("adapter-zip", input.blob, Reason::Other("store".into()), e.to_string())),
            });
        }
        if out.is_empty() {
            out.push(Err(self.unresolved(input, "zip_empty", "sin archivos")));
        }
        out
    }
}

/// `docx`/`xlsx`/`pptx` por la carpeta principal de un paquete OOXML, `odf` si trae
/// `mimetype` y `content.xml`, o `epub` si trae `mimetype` y `META-INF/container.xml`.
fn package_kind<R: Read + std::io::Seek>(archive: &zip::ZipArchive<R>) -> Option<&'static str> {
    let names: Vec<&str> = archive.file_names().collect();
    let has = |n: &str| names.contains(&n);
    if has("[Content_Types].xml") {
        let under = |dir: &str| names.iter().any(|n| n.starts_with(dir));
        return Some(if under("word/") {
            "docx"
        } else if under("xl/") {
            "xlsx"
        } else if under("ppt/") {
            "pptx"
        } else {
            "ooxml"
        });
    }
    if has("mimetype") && has("content.xml") {
        return Some("odf");
    }
    if has("mimetype") && has("META-INF/container.xml") {
        return Some("epub");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::Store;
    use std::io::Write;

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            z.add_directory("balances/", opts).unwrap();
            for (name, body) in files {
                z.start_file(*name, opts).unwrap();
                z.write_all(body).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    fn setup(name: &str, bytes: &[u8]) -> (Store, BlobStored) {
        let dir = std::env::temp_dir().join(format!("il-zip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(dir).unwrap();
        let blob = store.put(bytes, |h| Lineage { entity: h, generated_by: "test".into(), derived_from: vec![], provenance: None }).unwrap();
        let mut meta = ir::OpaqueMeta::new();
        meta.insert("fuente".into(), "prueba".into());
        (store, BlobStored { blob, size: bytes.len() as u64, declared_type: Some("zip".into()), provenance: "test".into(), meta, parent: None })
    }

    #[test]
    fn each_file_comes_back_as_a_nested_blob() {
        let bytes = zip(&[("balances/a.PDF", b"%PDF-1.7"), ("leeme.txt", b"hola")]);
        let (s, input) = setup("nested", &bytes);
        let z = ZipAdapter::new();
        assert!(z.claims(&bytes));
        let out: Vec<_> = z.adapt(&input, &bytes, &Ctx::new(1, &s)).into_iter().map(Result::unwrap).collect();
        let got: Vec<_> = out
            .iter()
            .map(|a| match a {
                Adapted::Nested(b) => (b.declared_type.clone().unwrap(), b.parent, b.meta == input.meta, s.get(&b.blob).unwrap()),
                other => panic!("un zip solo devuelve blobs: {other:?}"),
            })
            .collect();
        assert_eq!(got, [("pdf".into(), Some(input.blob), true, b"%PDF-1.7".to_vec()), ("txt".into(), Some(input.blob), true, b"hola".to_vec())]);
    }

    #[test]
    fn document_packages_are_not_unpacked() {
        for (files, kind) in [
            (vec![("[Content_Types].xml", &b"<Types/>"[..]), ("word/document.xml", b"<w:document/>")], "docx"),
            (vec![("mimetype", &b"application/epub+zip"[..]), ("META-INF/container.xml", b"<container/>")], "epub"),
        ] {
            let bytes = zip(&files);
            let (s, input) = setup(kind, &bytes);
            let out = ZipAdapter::new().adapt(&input, &bytes, &Ctx::new(1, &s));
            assert!(matches!(&out[..], [Err(u)] if u.reason == Reason::UnsupportedFormat(kind.into())), "{out:?}");
        }
    }
}

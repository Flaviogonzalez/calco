//! Zip: las entradas de un archivo comprimido, para que el flujo las vuelva a mirar con
//! [`crate::sniff`].
//!
//! Un zip con la forma de un paquete de documento (Office, OpenDocument, EPUB) es un documento,
//! no una carpeta: no se desarma y vuelve como [`Reason::Unsupported`].

use crate::ir::{Failure, Reason};
use std::io::{Cursor, Read, Seek};

/// Límites contra zips patológicos.
pub const MAX_ENTRIES: usize = 10_000;
pub const MAX_ENTRY_BYTES: u64 = 1 << 30;

/// Un archivo de adentro, con su ruta dentro del zip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Las entradas del zip, en orden; las carpetas no cuentan. El error de afuera es del zip
/// entero (ilegible, un paquete de documento, demasiadas entradas); los de adentro, de una
/// entrada.
pub fn entries(bytes: &[u8]) -> Result<Vec<Result<Entry, Failure>>, Failure> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| Failure::new(Reason::BrokenFile, format!("zip ilegible: {e}")))?;
    if let Some(kind) = package_kind(&archive) {
        return Err(Failure::new(Reason::Unsupported, format!("documento {kind} empaquetado como zip")));
    }
    if archive.len() > MAX_ENTRIES {
        return Err(Failure::new(Reason::Unsupported, format!("zip con {} entradas (máximo {MAX_ENTRIES})", archive.len())));
    }
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let mut entry = match archive.by_index(i) {
            Ok(e) if e.is_file() => e,
            Ok(_) => continue,
            Err(e) => {
                out.push(Err(Failure::new(Reason::BrokenFile, format!("entrada {i}: {e}"))));
                continue;
            }
        };
        let name = entry.name().to_string();
        if entry.size() > MAX_ENTRY_BYTES {
            out.push(Err(Failure::new(Reason::Unsupported, format!("{name}: {} bytes", entry.size()))));
            continue;
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        out.push(match (&mut entry).take(MAX_ENTRY_BYTES).read_to_end(&mut data) {
            Ok(_) => Ok(Entry { name, bytes: data }),
            Err(e) => Err(Failure::new(Reason::BrokenFile, format!("{name}: {e}"))),
        });
    }
    Ok(out)
}

/// `docx`/`xlsx`/`pptx` por la carpeta principal de un paquete OOXML, `odf` si trae
/// `mimetype` y `content.xml`, o `epub` si trae `mimetype` y `META-INF/container.xml`.
fn package_kind<R: Read + Seek>(archive: &zip::ZipArchive<R>) -> Option<&'static str> {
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

    #[test]
    fn each_file_comes_back_as_an_entry() {
        let bytes = zip(&[("balances/a.PDF", b"%PDF-1.7"), ("leeme.txt", b"hola")]);
        assert_eq!(crate::sniff(&bytes), crate::Kind::Zip);
        let got: Vec<Entry> = entries(&bytes).unwrap().into_iter().map(Result::unwrap).collect();
        assert_eq!(got, [Entry { name: "balances/a.PDF".into(), bytes: b"%PDF-1.7".to_vec() }, Entry { name: "leeme.txt".into(), bytes: b"hola".to_vec() }]);
    }

    #[test]
    fn document_packages_are_not_unpacked() {
        for files in [vec![("[Content_Types].xml", &b"<Types/>"[..]), ("word/document.xml", b"<w:document/>")], vec![("mimetype", &b"application/epub+zip"[..]), ("META-INF/container.xml", b"<container/>")]] {
            let err = entries(&zip(&files)).unwrap_err();
            assert_eq!(err.reason, Reason::Unsupported, "{err}");
        }
        assert_eq!(entries(b"PK\x03\x04basura").unwrap_err().reason, Reason::BrokenFile);
    }
}

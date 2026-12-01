use crate::ir::{Failure, Reason};
use std::io::{Cursor, Read, Seek};

/// Archives with more entries are rejected.
pub const MAX_ENTRIES: usize = 10_000;
/// Entries larger than this are rejected.
pub const MAX_ENTRY_BYTES: u64 = 1 << 30;

/// One file inside an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Path inside the archive.
    pub name: String,
    /// Uncompressed content.
    pub bytes: Vec<u8>,
}

/// Reads every file entry, rejecting document packages such as docx or epub.
pub fn entries(bytes: &[u8]) -> Result<Vec<Result<Entry, Failure>>, Failure> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| Failure::new(Reason::BrokenFile, format!("unreadable zip: {e}")))?;
    if let Some(kind) = package_kind(&archive) {
        return Err(Failure::new(Reason::Unsupported, format!("{kind} document packaged as zip")));
    }
    if archive.len() > MAX_ENTRIES {
        return Err(Failure::new(Reason::Unsupported, format!("zip with {} entries (max {MAX_ENTRIES})", archive.len())));
    }
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let mut entry = match archive.by_index(i) {
            Ok(e) if e.is_file() => e,
            Ok(_) => continue,
            Err(e) => {
                out.push(Err(Failure::new(Reason::BrokenFile, format!("entry {i}: {e}"))));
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
        let bytes = zip(&[("reports/a.PDF", b"%PDF-1.7"), ("readme.txt", b"hello")]);
        assert_eq!(crate::sniff(&bytes), crate::Kind::Zip);
        let got: Vec<Entry> = entries(&bytes).unwrap().into_iter().map(Result::unwrap).collect();
        assert_eq!(
            got,
            [
                Entry { name: "reports/a.PDF".into(), bytes: b"%PDF-1.7".to_vec() },
                Entry { name: "readme.txt".into(), bytes: b"hello".to_vec() }
            ]
        );
    }

    #[test]
    fn document_packages_are_not_unpacked() {
        for files in [
            vec![("[Content_Types].xml", &b"<Types/>"[..]), ("word/document.xml", b"<w:document/>")],
            vec![("mimetype", &b"application/epub+zip"[..]), ("META-INF/container.xml", b"<container/>")],
        ] {
            let err = entries(&zip(&files)).unwrap_err();
            assert_eq!(err.reason, Reason::Unsupported, "{err}");
        }
        assert_eq!(entries(b"PK\x03\x04basura").unwrap_err().reason, Reason::BrokenFile);
    }
}

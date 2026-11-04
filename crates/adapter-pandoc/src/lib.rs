//! Adaptador de Pandoc: lo que Pandoc ya resolvió entra al engine sin perder estructura.
//!
//! Reclama el AST de Pandoc en JSON (lo que escribe `pandoc -t json`, reconocible por su
//! `pandoc-api-version`) y lo traduce al frontend ([`ast`]). Si además encuentra el binario
//! (`$PANDOC` o `pandoc` en el PATH), reclama los formatos que el engine no lee por su cuenta
//! y que se reconocen por sus bytes (HTML, EPUB, ODT y RTF) y se los pasa a Pandoc para
//! obtener ese AST. Un docx no: lo lee su propio adaptador, que conserva la apariencia que
//! Pandoc descarta.

pub mod ast;

use broker::{Adapted, Adapter, Ctx, Output};
use ir::{BlobStored, Declarations, Reason, Unresolved};
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Hasta dónde se miran los bytes para reconocer un formato.
const SNIFF: usize = 512;

pub struct PandocAdapter {
    name: String,
    /// El binario, si hay uno.
    exe: Option<PathBuf>,
}

/// Un formato que solo Pandoc lee, con el nombre que le da `-f`.
fn reader(bytes: &[u8]) -> Option<&'static str> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(SNIFF)]).trim_start_matches('\u{feff}').trim_start().to_lowercase();
    if head.starts_with("{\\rtf") {
        return Some("rtf");
    }
    if head.starts_with("<!doctype html") || head.starts_with("<html") {
        return Some("html");
    }
    if bytes.starts_with(b"PK\x03\x04") {
        let mut z = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
        let mut mime = String::new();
        z.by_name("mimetype").ok()?.read_to_string(&mut mime).ok()?;
        return match mime.trim() {
            "application/epub+zip" => Some("epub"),
            "application/vnd.oasis.opendocument.text" => Some("odt"),
            _ => None,
        };
    }
    None
}

/// Un objeto JSON con la clave `pandoc-api-version`. Pandoc la escribe primero, pero otro
/// productor puede ordenar las claves: se busca en todo el archivo, y `adapt` valida la
/// versión.
fn is_ast(bytes: &[u8]) -> bool {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace());
    let key = b"\"pandoc-api-version\"";
    start.is_some_and(|i| bytes[i] == b'{') && bytes.windows(key.len()).any(|w| w == key)
}

impl PandocAdapter {
    /// Busca el binario en `$PANDOC` o en el PATH; sin él, solo lee el AST en JSON.
    pub fn new() -> Self {
        let candidates = std::env::var_os("PANDOC").map(PathBuf::from).into_iter().chain([PathBuf::from("pandoc")]);
        let exe = candidates.into_iter().find(|exe| Command::new(exe).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()));
        PandocAdapter { name: format!("adapter-pandoc@{}", env!("CARGO_PKG_VERSION")), exe }
    }

    /// Solo el AST en JSON, aunque haya binario.
    pub fn without_binary() -> Self {
        PandocAdapter { name: format!("adapter-pandoc@{}", env!("CARGO_PKG_VERSION")), exe: None }
    }

    pub fn has_binary(&self) -> bool {
        self.exe.is_some()
    }

    fn convert(&self, exe: &PathBuf, from: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut child = Command::new(exe).args(["-f", from, "-t", "json"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let mut stdin = child.stdin.take().ok_or("sin stdin")?;
        let input = bytes.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        writer.join().map_err(|_| "el hilo de escritura falló")?.map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok(out.stdout)
    }
}

impl Default for PandocAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl Adapter for PandocAdapter {
    fn name(&self) -> &str {
        &self.name
    }

    fn claims(&self, bytes: &[u8]) -> bool {
        is_ast(bytes) || (self.exe.is_some() && reader(bytes).is_some())
    }

    fn adapt(&self, input: &BlobStored, bytes: &[u8], _: &Ctx) -> Output<Adapted> {
        let fail = |reason: &str, detail: String| vec![Err(Unresolved::new("adapter-pandoc", input.blob, Reason::Other(reason.into()), detail))];
        let json = if is_ast(bytes) {
            bytes.to_vec()
        } else {
            let (Some(exe), Some(from)) = (&self.exe, reader(bytes)) else { return fail("pandoc", "sin binario de pandoc".into()) };
            match self.convert(exe, from, bytes) {
                Ok(j) => j,
                Err(e) => return fail("pandoc", e),
            }
        };
        let value: serde_json::Value = match serde_json::from_slice(&json) {
            Ok(v) => v,
            Err(e) => return fail("pandoc_json", e.to_string()),
        };
        let doc = match ast::document(&value, input.blob) {
            Ok(d) => d,
            Err(e) => return fail("pandoc_json", e),
        };
        // Pandoc no tiene papeles que declarar más allá de los niveles: el título viene en `meta`.
        vec![Ok(Adapted::Front { document: Box::new(doc), declared: Declarations::new() })]
    }
}

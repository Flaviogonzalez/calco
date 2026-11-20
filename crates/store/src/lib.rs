//! Blob store en disco, direccionado por contenido.
//!
//! ```text
//! <root>/blobs/<2 hex>/<multihash>         bytes, inmutables
//! <root>/blobs/<2 hex>/<multihash>.z       ídem, comprimido con deflate (blobs JSON)
//! <root>/lineage/<2 hex>/<multihash>.json  de dónde salió cada blob (modelo W3C PROV mínimo)
//! <root>/derived/<2 hex>/<padre>/<hijo>    índice inverso del linaje: qué salió de cada blob
//! <root>/quarantine/<etapa>/<multihash>.json
//! ```
//!
//! El linaje se recorre hacia arriba (`lineage`, de dónde salió) y hacia abajo (`derived`, qué
//! salió de él): de un PDF a su backend y a su documento. Un store temporal (`temporary`) se
//! borra al soltarlo: para correr sin dejar nada (`--dry-run`).
//!
//! Escribir dos veces el mismo contenido es un no-op, así que reintentar siempre es seguro.
//! El hash es siempre el del contenido sin comprimir: comprimir no cambia la identidad.

use ir::{Hash, Unresolved};
use serde::{Deserialize, Serialize};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// El linaje es parte del contrato: lo escribe quien produce el blob.
pub use ir::Lineage;

pub struct Store {
    root: PathBuf,
    /// Se borra al soltarlo.
    temporary: bool,
}

impl Drop for Store {
    fn drop(&mut self) {
        if self.temporary {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

impl Store {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        for d in ["blobs", "lineage", "derived", "quarantine"] {
            fs::create_dir_all(root.join(d))?;
        }
        Ok(Store { root, temporary: false })
    }

    /// Un store vacío en una carpeta temporal, que se borra al soltarlo.
    pub fn temporary() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("instant-layer-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut s = Store::open(root)?;
        s.temporary = true;
        Ok(s)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn shard(&self, dir: &str, h: &Hash, ext: &str) -> PathBuf {
        let s = h.to_string();
        // El prefijo "1220" es igual para todos: se fragmenta por el digest.
        self.root.join(dir).join(&s[4..6]).join(format!("{s}{ext}"))
    }

    /// Guarda bytes tal cual (PDFs, que ya vienen comprimidos) y su linaje. Devuelve el
    /// hash; si ya existían, no reescribe nada.
    pub fn put(&self, bytes: &[u8], lineage: impl FnOnce(Hash) -> Lineage) -> io::Result<Hash> {
        self.put_as(bytes, false, lineage)
    }

    /// Serializa un valor (IR, layout) como blob JSON comprimido. La geometría de una página
    /// ocupa ~500 KB en JSON y ~30 KB comprimida.
    pub fn put_json<T: Serialize>(&self, value: &T, lineage: impl FnOnce(Hash) -> Lineage) -> io::Result<Hash> {
        self.put_as(&serde_json::to_vec(value)?, true, lineage)
    }

    /// [`Store::put`] o, con `compress`, como un blob JSON de [`Store::put_json`] ya serializado.
    pub fn put_as(&self, bytes: &[u8], compress: bool, lineage: impl FnOnce(Hash) -> Lineage) -> io::Result<Hash> {
        let h = Hash::of(bytes);
        if !self.contains(&h) {
            if compress {
                let mut z = ZlibEncoder::new(Vec::with_capacity(bytes.len() / 8), Compression::default());
                z.write_all(bytes)?;
                write_atomic(&self.shard("blobs", &h, ".z"), &z.finish()?)?;
            } else {
                write_atomic(&self.shard("blobs", &h, ""), bytes)?;
            }
        }
        let lpath = self.shard("lineage", &h, ".json");
        if !lpath.exists() {
            let l = lineage(h);
            write_atomic(&lpath, &serde_json::to_vec_pretty(&l)?)?;
            self.index(&l)?;
        }
        Ok(h)
    }

    /// Anota el blob como derivado de cada uno de sus padres.
    fn index(&self, l: &Lineage) -> io::Result<()> {
        for parent in &l.derived_from {
            let dir = self.shard("derived", parent, "");
            fs::create_dir_all(&dir)?;
            let entry = dir.join(l.entity.to_string());
            if !entry.exists() {
                write_atomic(&entry, b"")?;
            }
        }
        Ok(())
    }

    /// Los blobs que salieron directamente de `h`, en orden estable.
    pub fn derived(&self, h: &Hash) -> io::Result<Vec<Hash>> {
        let dir = self.shard("derived", h, "");
        let mut out: Vec<Hash> = match fs::read_dir(&dir) {
            Ok(entries) => entries.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).collect(),
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        out.sort_by_key(|h| h.to_string());
        Ok(out)
    }

    /// Rearma el índice de derivados desde el linaje, para un store anterior al índice.
    /// Devuelve cuántos linajes leyó.
    pub fn reindex(&self) -> io::Result<usize> {
        let mut n = 0;
        for shard in fs::read_dir(self.root.join("lineage"))? {
            for f in fs::read_dir(shard?.path())? {
                let path = f?.path();
                if path.extension().is_some_and(|e| e == "json") {
                    let l: Lineage = serde_json::from_slice(&fs::read(&path)?)?;
                    self.index(&l)?;
                    n += 1;
                }
            }
        }
        Ok(n)
    }

    /// Los casos en cuarentena de un blob, de cualquier etapa.
    pub fn quarantined(&self, h: &Hash) -> io::Result<Vec<Unresolved>> {
        let (whole, per_surface) = (format!("{h}.json"), format!("{h}.s"));
        let mut paths = Vec::new();
        for stage in fs::read_dir(self.root.join("quarantine"))? {
            for f in fs::read_dir(stage?.path())? {
                let path = f?.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
                if name == whole || (name.starts_with(&per_surface) && name.ends_with(".json")) {
                    paths.push(path);
                }
            }
        }
        paths.sort();
        paths.iter().map(|p| Ok(serde_json::from_slice(&fs::read(p)?)?)).collect()
    }

    /// Bytes originales, sin importar cómo estén guardados.
    pub fn get(&self, h: &Hash) -> io::Result<Vec<u8>> {
        match fs::read(self.shard("blobs", h, "")) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let mut out = Vec::new();
                ZlibDecoder::new(fs::File::open(self.shard("blobs", h, ".z"))?).read_to_end(&mut out)?;
                Ok(out)
            }
            r => r,
        }
    }

    pub fn get_json<T: for<'de> Deserialize<'de>>(&self, h: &Hash) -> io::Result<T> {
        Ok(serde_json::from_slice(&self.get(h)?)?)
    }

    pub fn contains(&self, h: &Hash) -> bool {
        self.shard("blobs", h, "").exists() || self.shard("blobs", h, ".z").exists()
    }

    pub fn lineage(&self, h: &Hash) -> io::Result<Lineage> {
        Ok(serde_json::from_slice(&fs::read(self.shard("lineage", h, ".json"))?)?)
    }

    /// Registra un caso en cuarentena. El mismo caso dos veces queda como uno: un caso es la
    /// etapa, el blob y, si es de una sola, la superficie (`<blob>.s<n>.json`). Así las hojas
    /// rotas de un mismo PDF no se pisan entre sí.
    pub fn quarantine(&self, u: &Unresolved) -> io::Result<PathBuf> {
        let file = match u.surface {
            Some(s) => format!("{}.s{s}.json", u.input),
            None => format!("{}.json", u.input),
        };
        let path = self.root.join("quarantine").join(&u.stage).join(file);
        write_atomic(&path, &serde_json::to_vec_pretty(u)?)?;
        Ok(path)
    }
}

/// Escribe a un temporal y renombra, para que un lector nunca vea un archivo a medias. El
/// temporal es único por proceso y por escritura, así que varios hilos pueden escribir el
/// mismo blob a la vez.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "ruta sin directorio"))?;
    fs::create_dir_all(dir)?;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp{}-{n}", std::process::id()));
    fs::write(&tmp, bytes)?;
    match fs::rename(&tmp, path) {
        // Otro hilo o proceso escribió el mismo contenido primero: da igual quién gana.
        Err(_) if path.exists() => {
            let _ = fs::remove_file(&tmp);
            Ok(())
        }
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::Reason;

    fn tmp_store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("il-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store::open(dir).unwrap()
    }

    fn origin(h: Hash) -> Lineage {
        Lineage { entity: h, generated_by: "test".into(), derived_from: vec![], provenance: Some("memoria".into()) }
    }

    #[test]
    fn put_is_idempotent_and_keeps_first_lineage() {
        let s = tmp_store("idem");
        let a = s.put(b"%PDF-1.7", origin).unwrap();
        let b = s.put(b"%PDF-1.7", |h| Lineage { generated_by: "otro".into(), ..origin(h) }).unwrap();
        assert_eq!(a, b);
        assert_eq!(s.get(&a).unwrap(), b"%PDF-1.7");
        assert_eq!(s.lineage(&a).unwrap().generated_by, "test");
    }

    #[test]
    fn json_blobs_are_compressed_but_keep_content_identity() {
        let s = tmp_store("json");
        let value: Vec<String> = (0..2000).map(|i| format!("glifo {}", i % 7)).collect();
        let h = s.put_json(&value, origin).unwrap();
        assert_eq!(h, Hash::of(&serde_json::to_vec(&value).unwrap()));
        let on_disk = fs::metadata(s.shard("blobs", &h, ".z")).unwrap().len() as usize;
        assert!(on_disk * 10 < serde_json::to_vec(&value).unwrap().len(), "comprimido: {on_disk} bytes");
        assert_eq!(s.get_json::<Vec<String>>(&h).unwrap(), value);
        // El mismo contenido guardado sin comprimir es el mismo blob: no se duplica.
        assert_eq!(s.put(&serde_json::to_vec(&value).unwrap(), origin).unwrap(), h);
        assert!(!s.shard("blobs", &h, "").exists());
    }

    #[test]
    fn concurrent_writers_of_the_same_blob_agree() {
        let s = tmp_store("concurrent");
        let value: Vec<u32> = (0..50_000).collect();
        let hashes: Vec<Hash> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..8).map(|_| sc.spawn(|| s.put_json(&value, origin).unwrap())).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(hashes.windows(2).all(|w| w[0] == w[1]));
        assert_eq!(s.get_json::<Vec<u32>>(&hashes[0]).unwrap(), value);
        let leftovers = fs::read_dir(s.shard("blobs", &hashes[0], "").parent().unwrap()).unwrap().count();
        assert_eq!(leftovers, 1, "no quedan temporales");
    }

    #[test]
    fn derived_blob_points_to_parent() {
        let s = tmp_store("derived");
        let parent = s.put(b"zip", origin).unwrap();
        let child = s
            .put(b"pdf", |h| Lineage { entity: h, generated_by: "adapter-zip".into(), derived_from: vec![parent], provenance: None })
            .unwrap();
        assert_eq!(s.lineage(&child).unwrap().derived_from, vec![parent]);
    }

    #[test]
    fn derived_index_goes_down_the_lineage() {
        let s = tmp_store("down");
        let pdf = s.put(b"%PDF", origin).unwrap();
        let back = s.put_json(&"back", |h| Lineage { entity: h, generated_by: "adapter-pdf".into(), derived_from: vec![pdf], provenance: None }).unwrap();
        let doc = s.put_json(&"doc", |h| Lineage { entity: h, generated_by: "layout".into(), derived_from: vec![back], provenance: None }).unwrap();
        assert_eq!(s.derived(&pdf).unwrap(), vec![back]);
        assert_eq!(s.derived(&back).unwrap(), vec![doc]);
        assert!(s.derived(&doc).unwrap().is_empty());
        // Sin el índice, se rearma desde el linaje.
        fs::remove_dir_all(s.root().join("derived")).unwrap();
        assert!(s.derived(&pdf).unwrap().is_empty());
        assert_eq!(s.reindex().unwrap(), 3);
        assert_eq!(s.derived(&back).unwrap(), vec![doc]);
    }

    #[test]
    fn temporary_store_is_removed_when_dropped() {
        let s = Store::temporary().unwrap();
        let root = s.root().to_path_buf();
        s.put(b"x", origin).unwrap();
        assert!(root.exists());
        drop(s);
        assert!(!root.exists());
    }

    #[test]
    fn quarantine_writes_case_by_stage() {
        let s = tmp_store("quar");
        let h = Hash::of(b"basura");
        let p = s.quarantine(&Unresolved::new("router", h, Reason::Unrecognized, "magic bytes: 50 4b")).unwrap();
        assert!(p.starts_with(s.root().join("quarantine").join("router")));
        let back: Unresolved = serde_json::from_slice(&fs::read(p).unwrap()).unwrap();
        assert_eq!(back.reason, Reason::Unrecognized);
        assert_eq!(s.quarantined(&h).unwrap().len(), 1);
    }

    #[test]
    fn broken_surfaces_of_one_blob_do_not_overwrite_each_other() {
        let s = tmp_store("surfaces");
        let pdf = Hash::of(b"pdf");
        for surface in [3, 7] {
            s.quarantine(&Unresolved::new("adapter-pdf", pdf, Reason::PageCorrupt, "").on_surface(surface)).unwrap();
        }
        // El mismo caso otra vez sigue siendo uno.
        s.quarantine(&Unresolved::new("adapter-pdf", pdf, Reason::PageCorrupt, "").on_surface(7)).unwrap();
        let got: Vec<Option<u32>> = s.quarantined(&pdf).unwrap().iter().map(|u| u.surface).collect();
        assert_eq!(got, [Some(3), Some(7)]);
        assert!(s.quarantined(&Hash::of(b"otro")).unwrap().is_empty());
    }
}

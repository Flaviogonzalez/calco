//! Router: el núcleo que no conoce ninguna tecnología. Para cada blob busca el primer
//! adaptador que lo reclama (por sus bytes, nunca por la extensión), le pasa el blob y
//! reparte lo que devuelve: lo anidado vuelve a la cola, y el frontend, el backend y lo no
//! resuelto salen hacia quien llamó.
//!
//! El orden del registro es la prioridad: un adaptador más específico (un docx, que también es
//! un zip) va antes que uno más general.

use broker::{Adapted, Adapter, Ctx};
use ir::{BlobStored, Declarations, Document, Hash, Reason, Unresolved};
use std::collections::{HashSet, VecDeque};
use store::Store;

/// Lo que sale del router, aparte de lo que vuelve a la cola.
#[derive(Debug, Clone, PartialEq)]
pub enum Routed {
    /// Un frontend sin terminar, con el nombre del adaptador que lo entregó (para el linaje).
    Front { document: Box<Document>, declared: Declarations, by: String },
    Back { back: Hash, toc: Option<ir::Toc> },
    Unresolved(Unresolved),
}

pub struct Router<'a> {
    adapters: Vec<Box<dyn Adapter + 'a>>,
}

/// Qué pasó con cada blob.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stats {
    pub blobs: usize,
    /// Blobs anidados que volvieron a la cola.
    pub nested: usize,
    /// Blobs repetidos que no se procesaron otra vez.
    pub repeated: usize,
}

impl<'a> Router<'a> {
    pub fn new() -> Self {
        Router { adapters: Vec::new() }
    }

    /// Suma un adaptador con menos prioridad que los anteriores.
    pub fn adapter(mut self, a: impl Adapter + 'a) -> Self {
        self.adapters.push(Box::new(a));
        self
    }

    /// Los adaptadores registrados, en orden de prioridad.
    pub fn names(&self) -> Vec<&str> {
        self.adapters.iter().map(|a| a.name()).collect()
    }

    /// Procesa los blobs y todo lo que salga de adentro de ellos. Mismo contenido, mismo
    /// resultado: un blob que ya pasó no se procesa de nuevo. El router lee los bytes del
    /// store; los adaptadores solo ven el `Ctx`.
    pub fn run(&self, blobs: impl IntoIterator<Item = BlobStored>, ctx: &Ctx, store: &Store, mut sink: impl FnMut(Routed)) -> Stats {
        let mut queue: VecDeque<BlobStored> = blobs.into_iter().collect();
        let mut seen = HashSet::new();
        let mut stats = Stats::default();
        while let Some(blob) = queue.pop_front() {
            if !seen.insert(blob.blob) {
                stats.repeated += 1;
                continue;
            }
            stats.blobs += 1;
            let (by, out) = self.route(&blob, ctx, store);
            for r in out {
                match r {
                    Ok(Adapted::Nested(b)) => {
                        stats.nested += 1;
                        queue.push_back(b);
                    }
                    Ok(Adapted::Front { document, declared }) => sink(Routed::Front { document, declared, by: by.clone() }),
                    Ok(Adapted::Back { back, toc }) => sink(Routed::Back { back, toc }),
                    Err(u) => sink(Routed::Unresolved(u)),
                }
            }
        }
        stats
    }

    /// El nombre de quien lo resolvió (el adaptador, o el router si nadie) y lo que salió.
    fn route(&self, blob: &BlobStored, ctx: &Ctx, store: &Store) -> (String, broker::Output<Adapted>) {
        let bytes = match store.get(&blob.blob) {
            Ok(b) => b,
            Err(e) => return ("router".into(), vec![Err(Unresolved::new("router", blob.blob, Reason::Other("store".into()), e.to_string()))]),
        };
        match self.adapters.iter().find(|a| a.claims(&bytes)) {
            Some(a) => (a.name().to_string(), a.adapt(blob, &bytes, ctx)),
            None => {
                let magic: Vec<String> = bytes.iter().take(8).map(|b| format!("{b:02x}")).collect();
                ("router".into(), vec![Err(Unresolved::new("router", blob.blob, Reason::Unrecognized, format!("magic bytes: {}", magic.join(" "))))])
            }
        }
    }
}

impl Default for Router<'_> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::Lineage;

    /// Reclama lo que empieza con `prefix`; si el blob dice `abrir:<x>`, devuelve `x` anidado.
    struct Fake {
        prefix: &'static [u8],
        name: &'static str,
    }

    impl Adapter for Fake {
        fn name(&self) -> &str {
            self.name
        }
        fn claims(&self, bytes: &[u8]) -> bool {
            bytes.starts_with(self.prefix)
        }
        fn adapt(&self, blob: &BlobStored, bytes: &[u8], ctx: &Ctx) -> broker::Output<Adapted> {
            if let Some(inner) = bytes.strip_prefix(b"abrir:") {
                let h = ctx.put(inner, |h| Lineage { entity: h, generated_by: self.name.into(), derived_from: vec![blob.blob], provenance: None }).unwrap();
                return vec![Ok(Adapted::Nested(stored(h, inner, Some(blob.blob))))];
            }
            vec![Ok(Adapted::Back { back: blob.blob, toc: None }), Err(Unresolved::new(self.name, blob.blob, Reason::PageCorrupt, "").on_surface(1))]
        }
    }

    fn put(store: &Store, bytes: &[u8], parent: Option<Hash>) -> BlobStored {
        let blob = store.put(bytes, |h| Lineage { entity: h, generated_by: "test".into(), derived_from: vec![], provenance: None }).unwrap();
        stored(blob, bytes, parent)
    }

    fn stored(blob: Hash, bytes: &[u8], parent: Option<Hash>) -> BlobStored {
        BlobStored { blob, size: bytes.len() as u64, declared_type: None, provenance: "test".into(), meta: Default::default(), parent }
    }

    fn store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("il-router-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Store::open(dir).unwrap()
    }

    #[test]
    fn first_claiming_adapter_wins_and_nested_blobs_come_back() {
        let s = store("route");
        let router = Router::new().adapter(Fake { prefix: b"abrir:", name: "caja" }).adapter(Fake { prefix: b"", name: "todo" });
        let blobs = [put(&s, b"abrir:hoja", None), put(&s, b"hoja", None), put(&s, b"abrir:hoja", None)];
        let mut out = Vec::new();
        let stats = router.run(blobs, &Ctx::new(1, &s), &s, |r| out.push(r));
        // La caja se abre y su contenido es el mismo blob que el segundo: se procesa una vez.
        assert_eq!(stats, Stats { blobs: 2, nested: 1, repeated: 2 });
        let hoja = Hash::of(b"hoja");
        assert!(matches!(&out[..], [Routed::Back { back, .. }, Routed::Unresolved(u)] if *back == hoja && u.surface == Some(1) && u.stage == "todo"), "{out:?}");
    }

    #[test]
    fn nobody_claims_it_and_it_says_why() {
        let s = store("none");
        let mut out = Vec::new();
        Router::new().adapter(Fake { prefix: b"%PDF", name: "pdf" }).run([put(&s, b"\x89PNG\r\n\x1a\n", None)], &Ctx::new(1, &s), &s, |r| out.push(r));
        assert!(matches!(&out[..], [Routed::Unresolved(u)] if u.reason == Reason::Unrecognized && u.detail.contains("89 50 4e 47")), "{out:?}");
    }
}

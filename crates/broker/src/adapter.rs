//! Los dos primitivos del engine: un [`Adapter`] lleva un formato a los contratos (frontend,
//! backend o ambos) y un [`Reconstructor`] levanta un frontend desde un backend. El núcleo
//! no conoce ninguna tecnología: solo habla con estos traits.
//!
//! Lo único que ven del host es el [`Ctx`]: hilos y un store direccionado por contenido
//! ([`Blobs`]: guardar con linaje, leer por hash). Ni la cuarentena, ni el índice de
//! derivados, ni la carpeta del store: esa frontera chica es la que permite, algún día,
//! correr un adaptador en otro proceso o en wasm con los mismos mensajes. El frontend sale por
//! valor y lo termina y lo guarda el host.

use crate::Output;
use ir::{BlobStored, Document, Hash, Lineage};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io;
use std::sync::Mutex;

pub use ir::Adapted;

pub trait Adapter {
    /// Nombre con versión, para el linaje.
    fn name(&self) -> &str;

    /// Si reconoce el formato, por los bytes: la extensión y el tipo declarado no cuentan.
    fn claims(&self, bytes: &[u8]) -> bool;

    fn adapt(&self, blob: &BlobStored, bytes: &[u8], ctx: &Ctx) -> Output<Adapted>;
}

pub trait Reconstructor {
    fn name(&self) -> &str;

    /// `back` es un `Back` guardado. El documento sale sin terminar: la jerarquía (con la
    /// que declaró el adaptador) y los estilos los pone el host.
    fn raise(&self, back: Hash, ctx: &Ctx) -> Output<Document>;
}

/// El store, visto desde un adaptador: guardar y leer por contenido, nada más.
pub trait Blobs: Sync {
    /// Guarda `bytes` (comprimidos si `compress`, para los blobs JSON) con su linaje y
    /// devuelve su hash. Guardar dos veces lo mismo es un no-op.
    fn put(&self, bytes: &[u8], compress: bool, lineage: &mut dyn FnMut(Hash) -> Lineage) -> io::Result<Hash>;

    fn get(&self, h: &Hash) -> io::Result<Vec<u8>>;
}

impl Blobs for store::Store {
    fn put(&self, bytes: &[u8], compress: bool, lineage: &mut dyn FnMut(Hash) -> Lineage) -> io::Result<Hash> {
        self.put_as(bytes, compress, lineage)
    }

    fn get(&self, h: &Hash) -> io::Result<Vec<u8>> {
        store::Store::get(self, h)
    }
}

/// Lo que el engine le presta a un adaptador o un reconstructor: hilos y blobs.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    jobs: usize,
    blobs: &'a dyn Blobs,
}

impl std::fmt::Debug for Ctx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Ctx").field("jobs", &self.jobs).finish_non_exhaustive()
    }
}

impl<'a> Ctx<'a> {
    pub fn new(jobs: usize, blobs: &'a dyn Blobs) -> Self {
        Ctx { jobs: jobs.max(1), blobs }
    }

    pub fn jobs(&self) -> usize {
        self.jobs
    }

    /// Guarda bytes tal cual (un PDF, una imagen) con su linaje.
    pub fn put(&self, bytes: &[u8], lineage: impl FnOnce(Hash) -> Lineage) -> io::Result<Hash> {
        let mut once = Some(lineage);
        self.blobs.put(bytes, false, &mut |h| once.take().expect("el linaje se pide una vez")(h))
    }

    /// Guarda un valor como blob JSON comprimido, con su linaje.
    pub fn put_json<T: Serialize>(&self, value: &T, lineage: impl FnOnce(Hash) -> Lineage) -> io::Result<Hash> {
        let mut once = Some(lineage);
        self.blobs.put(&serde_json::to_vec(value)?, true, &mut |h| once.take().expect("el linaje se pide una vez")(h))
    }

    pub fn get(&self, h: &Hash) -> io::Result<Vec<u8>> {
        self.blobs.get(h)
    }

    pub fn get_json<T: DeserializeOwned>(&self, h: &Hash) -> io::Result<T> {
        Ok(serde_json::from_slice(&self.blobs.get(h)?)?)
    }

    /// `f` sobre cada elemento, repartido entre `jobs` hilos, y los resultados en el orden de
    /// `items`. Cada hilo arma su estado con `init` (un motor de OCR, por ejemplo) y lo usa
    /// para todos sus elementos.
    pub fn par_map<T, R, S>(&self, items: Vec<T>, init: impl Fn() -> S + Sync, f: impl Fn(&S, T) -> R + Sync) -> Vec<R>
    where
        T: Send,
        R: Send,
    {
        let n = items.len();
        let threads = self.jobs.min(n);
        if threads <= 1 {
            let state = init();
            return items.into_iter().map(|x| f(&state, x)).collect();
        }
        let queue = Mutex::new(items.into_iter().enumerate());
        let done = Mutex::new(Vec::with_capacity(n));
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    let state = init();
                    loop {
                        let Some((i, x)) = queue.lock().unwrap().next() else { break };
                        let r = f(&state, x);
                        done.lock().unwrap().push((i, r));
                    }
                });
            }
        });
        let mut done = done.into_inner().unwrap();
        done.sort_by_key(|(i, _)| *i);
        done.into_iter().map(|(_, r)| r).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn par_map_keeps_order_and_builds_one_state_per_thread() {
        let inits = AtomicUsize::new(0);
        let s = store::Store::temporary().unwrap();
        let out = Ctx::new(4, &s).par_map(
            (0..100).collect(),
            || inits.fetch_add(1, Ordering::Relaxed),
            |_, x: u32| x * 2,
        );
        assert_eq!(out, (0..100).map(|x| x * 2).collect::<Vec<_>>());
        assert!(inits.load(Ordering::Relaxed) <= 4);
    }

    #[test]
    fn one_job_runs_in_place() {
        let s = store::Store::temporary().unwrap();
        let out = Ctx::new(1, &s).par_map(vec!["a", "b"], || std::thread::current().id(), |id, s| (*id == std::thread::current().id(), s));
        assert_eq!(out, [(true, "a"), (true, "b")]);
    }
}

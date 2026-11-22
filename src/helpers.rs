//! Comodidades para escribir un flujo: repartir trabajo entre hilos y recorrer las páginas de
//! un PDF. No deciden nada; lo que se hace con cada página lo dice la función que se les pasa.

use std::sync::Mutex;

/// La mitad de los procesadores lógicos (al menos uno): con OCR, cada hilo lanza un proceso.
pub fn default_jobs() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1))
}

/// `f` sobre cada elemento, repartido entre `jobs` hilos, y los resultados en el orden de
/// `items`. Cada hilo arma su estado con `init` (un motor de OCR, por ejemplo) y lo usa para
/// todos sus elementos.
pub fn par_map<T, R, S>(jobs: usize, items: Vec<T>, init: impl Fn() -> S + Sync, f: impl Fn(&S, T) -> R + Sync) -> Vec<R>
where
    T: Send,
    R: Send,
{
    let n = items.len();
    let threads = jobs.min(n);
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
                    let Some((i, x)) = queue.lock().unwrap_or_else(|e| e.into_inner()).next() else { break };
                    let r = f(&state, x);
                    done.lock().unwrap_or_else(|e| e.into_inner()).push((i, r));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// Las páginas de un PDF, una superficie por página.
///
/// La geometría se extrae en serie (pdfium no gana nada en paralelo, ver [`crate::pdf`]) y
/// después `f` corre en paralelo con la página, su geometría o el motivo por el que no se pudo
/// extraer, y el estado de su hilo. `f` puede renderizar con [`crate::pdf::Doc::render`]: el
/// documento está detrás de un lock.
#[cfg(feature = "pdf")]
pub fn pdf_pages<S, R: Send>(doc: &crate::pdf::Doc, jobs: usize, init: impl Fn() -> S + Sync, f: impl Fn(&S, u32, Result<crate::ir::Geometry, crate::ir::Failure>) -> R + Sync) -> Vec<R> {
    let pages: Vec<_> = (0..doc.pages()).map(|i| (i, doc.geometry(i))).collect();
    par_map(jobs, pages, init, |s, (i, g)| f(s, i, g))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn par_map_keeps_order_and_builds_one_state_per_thread() {
        let inits = AtomicUsize::new(0);
        let out = par_map(4, (0..100).collect(), || inits.fetch_add(1, Ordering::Relaxed), |_, x: u32| x * 2);
        assert_eq!(out, (0..100).map(|x| x * 2).collect::<Vec<_>>());
        assert!(inits.load(Ordering::Relaxed) <= 4);
    }

    #[test]
    fn one_job_runs_in_place() {
        let out = par_map(1, vec!["a", "b"], || std::thread::current().id(), |id, s| (*id == std::thread::current().id(), s));
        assert_eq!(out, [(true, "a"), (true, "b")]);
    }
}

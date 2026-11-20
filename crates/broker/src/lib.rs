//! La frontera entre el host y lo que produce geometría: el trait [`Adapter`] y el [`Ctx`]
//! que el host le presta (hilos y blobs por contenido). Lo que cada uno hace adentro (las
//! pasadas de un PDF) no pasa por acá.

mod adapter;

pub use adapter::{Adapted, Adapter, Blobs, Ctx};

use ir::Unresolved;

/// Lo que sale de un adaptador: lo resuelto y, en el mismo orden, lo que
/// va a cuarentena.
pub type Output<T> = Vec<Result<T, Unresolved>>;

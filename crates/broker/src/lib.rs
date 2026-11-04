//! La frontera entre el host y lo que produce documentos: los traits [`Adapter`] y
//! [`Reconstructor`], y el [`Ctx`] que el host les presta (hilos y blobs por contenido).
//! Lo que cada uno hace adentro (las pasadas de un PDF, las estrategias de Layout) no pasa por
//! acá.

mod adapter;

pub use adapter::{Adapted, Adapter, Blobs, Ctx, Reconstructor};

use ir::Unresolved;

/// Lo que sale de un adaptador o un reconstructor: lo resuelto y, en el mismo orden, lo que
/// va a cuarentena.
pub type Output<T> = Vec<Result<T, Unresolved>>;

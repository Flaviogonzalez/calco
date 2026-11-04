//! Tipos compartidos por todas las etapas: los dos contratos del engine (el frontend, un
//! documento como árbol de bloques, y el backend, la geometría de sus superficies), los
//! mensajes de cada canal y el identificador por contenido.
//!
//! Cambiar algo acá rompe a todas las pasadas, por eso cada contrato lleva versión explícita
//! y su JSON Schema está versionado en `schema/` (ver [`schemas`]).

mod back;
mod front;
mod geometry;
mod hash;
mod messages;
mod schema;
pub mod token;

pub use back::*;
pub use front::*;
pub use geometry::*;
pub use hash::Hash;
pub use messages::*;
pub use schema::{example, schemas};

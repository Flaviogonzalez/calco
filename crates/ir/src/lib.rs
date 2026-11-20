//! Tipos compartidos por todas las etapas: el contrato del engine (el backend: la geometría
//! cruda de cada superficie y su versión normalizada, en palabras y líneas), los mensajes de
//! cada canal y el identificador por contenido.
//!
//! Cambiar algo acá rompe a todas las pasadas, por eso cada contrato lleva versión explícita
//! y su JSON Schema está versionado en `schema/` (ver [`schemas`]).

mod back;
mod geometry;
mod hash;
mod messages;
mod schema;
mod normalized;

pub use back::*;
pub use geometry::*;
pub use hash::Hash;
pub use messages::*;
pub use normalized::*;
pub use schema::schemas;

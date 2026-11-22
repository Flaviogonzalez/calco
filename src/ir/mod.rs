//! Los contratos: la geometría cruda de una superficie, su versión normalizada (palabras y
//! líneas) y el documento que arma un flujo, con la traza de cada superficie.
//!
//! Regla de forma: cada campo tiene siempre la misma forma. No hay `null` ni opcionales que
//! bifurquen; lo que no se sabe tiene un valor definido y documentado (negro para un color que
//! el PDF no declara, cadena vacía para una propiedad ausente).
//!
//! Cada contrato tiene su JSON Schema versionado en `schema/` (ver [`schemas`]), para
//! consumirlo sin estos tipos de Rust.

mod document;
mod geometry;
mod normal;
mod schema;

pub use document::*;
pub use geometry::*;
pub use normal::*;
pub use schema::schemas;

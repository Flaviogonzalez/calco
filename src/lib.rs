//! instant-layer: herramientas para llevar un documento a glifos confiables.
//!
//! Es una caja de herramientas, no un programa. Cada módulo hace una cosa y devuelve lo que
//! hizo; ninguno decide qué camino toma una página. Esa decisión es la **política**, y la
//! escribe quien usa la librería, con el conocimiento de su corpus:
//!
//! ```ignore
//! let doc = pdf::Doc::open(&pdfium, bytes)?;
//! for i in 0..doc.pages() {
//!     let mut g = doc.geometry(i)?;
//!     let s = signals::measure(&g);
//!     if s.glyphs < 20 && s.image_cover > 0.5 {
//!         let read = ocr.read_oriented(&doc.render(i, ocr.dpi())?)?;
//!         tesseract::apply(&mut g, read.words, tesseract::Mode::Add);
//!     }
//!     let words = normalize::surface(&g);
//! }
//! ```
//!
//! Las capas, de abajo hacia arriba:
//!
//! - **Herramientas** (siempre): [`ir`] (los contratos), [`normalize`] (glifos → palabras →
//!   líneas), [`signals`] (medidas que no deciden), [`lexicon`] (un recurso que pone el
//!   corpus), [`image`], [`events`] (cuánto tardó cada etapa, aparte del documento).
//! - **Formatos y motores** (features): [`pdf`], [`tesseract`], [`zip`].
//! - **Comodidades** (feature `helpers`): paralelismo y recorrido de páginas.
//! - **Depuración visual** (feature `debug`): superficies con sus palabras encima, en PNG.
//! - **Política declarativa** (feature `cli`): reglas en JSON, el [`runner`] que las aplica y el
//!   binario `instant-layer` (run, explain, bench, serve).
//!
//! Lo que no hay acá: umbrales de un corpus, léxicos, ni reglas de negocio.

#[cfg(feature = "cli")]
pub mod bench;
pub mod events;
pub mod image;
pub mod ir;
pub mod lexicon;
pub mod normalize;
pub mod signals;

#[cfg(feature = "debug")]
pub mod debug;
#[cfg(feature = "helpers")]
pub mod helpers;
#[cfg(feature = "pdf")]
pub mod pdf;
#[cfg(feature = "cli")]
pub mod rules;
#[cfg(feature = "cli")]
pub mod runner;
#[cfg(feature = "tesseract")]
pub mod tesseract;
#[cfg(feature = "zip")]
pub mod zip;

/// El formato de unos bytes, por su contenido: la extensión y el tipo declarado no cuentan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Zip,
    Unknown,
}

/// Firmas de zip (entrada local, zip vacío y zip partido).
const ZIP_SIGNATURES: [&[u8]; 3] = [b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"];

/// La especificación de PDF tolera basura antes del encabezado (los lectores buscan en el
/// primer KB), pero lo que empieza con la firma de un zip es un zip aunque lleve un PDF sin
/// comprimir a pocos bytes del principio.
pub fn sniff(bytes: &[u8]) -> Kind {
    if ZIP_SIGNATURES.iter().any(|s| bytes.starts_with(s)) {
        Kind::Zip
    } else if find(&bytes[..bytes.len().min(1024)], b"%PDF-").is_some() {
        Kind::Pdf
    } else {
        Kind::Unknown
    }
}

pub(crate) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_reads_content_not_names() {
        assert_eq!(sniff(b"%PDF-1.7\n..."), Kind::Pdf);
        assert_eq!(sniff(b"\r\n\r\n%PDF-1.4"), Kind::Pdf, "basura antes del encabezado");
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n...."), Kind::Unknown);
        let mut zipped = b"PK\x03\x04".to_vec();
        zipped.extend([0u8; 26]);
        zipped.extend(b"balance.pdf%PDF-1.7");
        assert_eq!(sniff(&zipped), Kind::Zip, "un zip con un PDF sin comprimir es un zip");
    }
}

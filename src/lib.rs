//! Tools for turning documents into trustworthy glyphs, with provenance and a trace for every decision.

#![warn(missing_docs)]

mod error;
/// Timing events, kept out of the `Document` so it stays deterministic.
pub mod events;
/// Grayscale raster images and the operations OCR needs.
pub mod image;
/// The output contracts: document, geometry and normalized surface.
pub mod ir;
/// Word lists for judging whether text reads as language.
pub mod lexicon;
/// Turning raw geometry into words and lines.
pub mod normalize;
/// Cheap per-surface measurements used to route pages.
pub mod signals;

/// Overlay rendering for visual debugging.
#[cfg(feature = "debug")]
pub mod debug;
/// Parallel iteration helpers.
#[cfg(feature = "helpers")]
pub mod helpers;
/// PDF reading through pdfium and lopdf.
#[cfg(feature = "pdf")]
pub mod pdf;
/// Declarative JSON policy: rules over signals.
#[cfg(feature = "policy")]
pub mod rules;
/// A ready-made engine that applies a [`rules::Policy`] to documents.
#[cfg(feature = "policy")]
pub mod runner;
/// OCR through an external Tesseract process.
#[cfg(feature = "tesseract")]
pub mod tesseract;
/// Reading zip archives entry by entry.
#[cfg(feature = "zip")]
pub mod zip;

pub use error::Error;

/// The container format detected from a file's leading bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A PDF, possibly with junk before the header.
    Pdf,
    /// A zip archive.
    Zip,
    /// Anything else.
    Unknown,
}

const ZIP_SIGNATURES: [&[u8]; 3] = [b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"];

/// Detects the container format from the first bytes of a file.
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
        assert_eq!(sniff(b"\r\n\r\n%PDF-1.4"), Kind::Pdf, "junk before the header");
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n...."), Kind::Unknown);
        let mut zipped = b"PK\x03\x04".to_vec();
        zipped.extend([0u8; 26]);
        zipped.extend(b"balance.pdf%PDF-1.7");
        assert_eq!(sniff(&zipped), Kind::Zip, "a zip holding an uncompressed PDF is a zip");
    }
}

//! Revisiones incrementales.
//!
//! Cada revisión termina en `startxref N %%EOF`, con N apuntando a su tabla (o stream) de
//! referencias. Contar `%%EOF` no alcanza: un PDF linealizado trae uno extra después de la
//! sección de la primera página, y ese lleva `startxref 0` (anexo F de ISO 32000).
//! Entonces un `%%EOF` cierra una revisión solo si su `startxref` apunta a un xref real.

use crate::find;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revisions {
    /// Fin (exclusivo, con el salto de línea final) de cada revisión, en orden.
    pub ends: Vec<usize>,
}

impl Revisions {
    /// Cantidad de actualizaciones incrementales sobre el documento original.
    pub fn updates(&self) -> usize {
        self.ends.len().saturating_sub(1)
    }

    /// Los bytes del documento original (sin las actualizaciones), si las hubo. Un PDF firmado
    /// es el original más una actualización que no cambia el contenido.
    pub fn original<'b>(&self, bytes: &'b [u8]) -> Option<&'b [u8]> {
        (self.updates() > 0).then(|| &bytes[..self.ends[0]])
    }
}

pub fn revisions(bytes: &[u8]) -> Revisions {
    let mut ends = Vec::new();
    let mut from = 0;
    while let Some(i) = find(&bytes[from..], b"%%EOF") {
        let at = from + i;
        from = at + 5;
        if closes_revision(bytes, at) {
            ends.push(skip_eol(bytes, at + 5));
        }
    }
    Revisions { ends }
}

/// ¿El `%%EOF` en `at` cierra una revisión? Busca `startxref` en los bytes anteriores.
fn closes_revision(bytes: &[u8], at: usize) -> bool {
    let window = &bytes[at.saturating_sub(64)..at];
    let Some(sx) = rfind(window, b"startxref") else { return false };
    let num: String = window[sx + 9..].iter().map(|&b| b as char).filter(|c| !c.is_whitespace()).collect();
    let Ok(offset) = num.parse::<usize>() else { return false };
    // offset 0: sección de primera página de un PDF linealizado, no una revisión.
    offset > 0 && offset < at && points_to_xref(&bytes[offset..at])
}

/// Una tabla clásica (`xref`) o un xref stream (`N G obj`).
fn points_to_xref(b: &[u8]) -> bool {
    let b = trim_start(b);
    if b.starts_with(b"xref") {
        return true;
    }
    let mut parts = b.split(|c| c.is_ascii_whitespace()).filter(|p| !p.is_empty());
    let digits = |p: Option<&[u8]>| p.is_some_and(|p| p.iter().all(u8::is_ascii_digit));
    digits(parts.next()) && digits(parts.next()) && parts.next().is_some_and(|p| p.starts_with(b"obj"))
}

fn skip_eol(bytes: &[u8], mut i: usize) -> usize {
    if bytes.get(i) == Some(&b'\r') {
        i += 1;
    }
    if bytes.get(i) == Some(&b'\n') {
        i += 1;
    }
    i
}

fn trim_start(b: &[u8]) -> &[u8] {
    let n = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
    &b[n..]
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::fixtures::*;

    #[test]
    fn single_revision() {
        let pdf = minimal_pdf("");
        let r = revisions(&pdf);
        assert_eq!(r.ends, vec![pdf.len()]);
        assert_eq!(r.updates(), 0);
    }

    #[test]
    fn incremental_update_is_detected_and_cut_at_original_end() {
        let original = minimal_pdf("");
        let signed = append_update(original.clone());
        let r = revisions(&signed);
        assert_eq!(r.updates(), 1);
        assert_eq!(&signed[..r.ends[0]], &original[..]);
    }

    #[test]
    fn linearized_first_page_eof_is_not_a_revision() {
        let pdf = minimal_pdf("1 0 obj\n<< /Linearized 1 >>\nendobj\nxref\n0 0\ntrailer\n<< >>\nstartxref\n0\n%%EOF\n");
        assert_eq!(revisions(&pdf).updates(), 0);
    }

    #[test]
    fn eof_inside_content_without_startxref_is_ignored() {
        let pdf = minimal_pdf("% comentario con %%EOF adentro\n");
        assert_eq!(revisions(&pdf).updates(), 0);
    }
}

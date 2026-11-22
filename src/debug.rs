//! Depuración visual: la superficie renderizada con la caja de cada palabra encima, coloreada
//! por origen y confianza, como PNG. Es lo mismo para una persona (el visor) que para un agente
//! (que puede mirar la imagen).
//!
//! Colores: azul, texto nativo; violeta, reparado; verde, OCR. Una palabra con confianza menor
//! a [`DOUBTFUL`] va en rojo, sea del origen que sea, y las imágenes van en amarillo.

use crate::image::Gray;
use crate::ir::{BBox, Normal, Source};
use std::io::Write;

/// Por debajo de esta confianza la palabra se marca en rojo.
pub const DOUBTFUL: f32 = 0.6;

pub const NATIVE: [u8; 3] = [30, 90, 230];
pub const REPAIRED: [u8; 3] = [150, 40, 200];
pub const OCR: [u8; 3] = [20, 160, 60];
pub const LOW: [u8; 3] = [230, 30, 30];
pub const IMAGE: [u8; 3] = [230, 180, 0];

/// Una imagen RGB de 8 bits, fila por fila.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Rgb {
    pub fn from_gray(g: &Gray) -> Self {
        Rgb { width: g.width, height: g.height, pixels: g.pixels.iter().flat_map(|&p| [p, p, p]).collect() }
    }

    /// El borde de una caja en píxeles, de `thick` píxeles de ancho, recortado a la imagen.
    pub fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: [u8; 3], thick: usize) {
        let clamp = |v: f32, max: usize| (v.max(0.0) as usize).min(max.saturating_sub(1));
        let (x0, x1, y0, y1) = (clamp(x0, self.width), clamp(x1, self.width), clamp(y0, self.height), clamp(y1, self.height));
        for t in 0..thick {
            for x in x0..=x1 {
                self.put(x, (y0 + t).min(y1), color);
                self.put(x, y1.saturating_sub(t).max(y0), color);
            }
            for y in y0..=y1 {
                self.put((x0 + t).min(x1), y, color);
                self.put(x1.saturating_sub(t).max(x0), y, color);
            }
        }
    }

    fn put(&mut self, x: usize, y: usize, c: [u8; 3]) {
        let i = (y * self.width + x) * 3;
        self.pixels[i..i + 3].copy_from_slice(&c);
    }

    /// PNG de 8 bits por canal, comprimido.
    pub fn to_png(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity((self.width * 3 + 1) * self.height);
        for row in self.pixels.chunks_exact(self.width * 3) {
            raw.push(0);
            raw.extend_from_slice(row);
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&raw).expect("en memoria");
        let data = z.finish().expect("en memoria");
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend((self.width as u32).to_be_bytes());
        ihdr.extend((self.height as u32).to_be_bytes());
        ihdr.extend([8, 2, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &data);
        chunk(&mut out, b"IEND", &[]);
        out
    }
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend(crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in bytes {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// El color de una palabra.
pub fn color(source: Source, confidence: f32) -> [u8; 3] {
    if confidence < DOUBTFUL {
        return LOW;
    }
    match source {
        Source::Native => NATIVE,
        Source::Repaired => REPAIRED,
        Source::Ocr => OCR,
    }
}

/// La superficie `page` (renderizada a `dpi`) con las palabras y las imágenes de `n` encima.
pub fn overlay(page: &Gray, n: &Normal, dpi: u32) -> Rgb {
    let k = dpi as f32 / 72.0;
    let mut img = Rgb::from_gray(page);
    let px = |b: &BBox| (b.x0 * k, b.y0 * k, b.x1 * k, b.y1 * k);
    for i in &n.images {
        let (x0, y0, x1, y1) = px(&i.bbox);
        img.rect(x0, y0, x1, y1, IMAGE, 2);
    }
    // Las líneas giradas vienen en su marco de lectura y se dibujan sobre la página.
    for l in &n.lines {
        for w in &l.words {
            let (x0, y0, x1, y1) = px(&l.on_surface(&w.bbox));
            img.rect(x0, y0, x1, y1, color(w.source, w.confidence), 1);
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Line, Word};

    #[test]
    fn crc_matches_the_png_reference() {
        // CRC de "IEND", el mismo en todos los PNG.
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn words_are_drawn_with_their_color() {
        let page = Gray { width: 20, height: 20, pixels: vec![255; 400] };
        let word = |source, confidence| Word { text: "x".into(), bbox: BBox { x0: 2.0, y0: 2.0, x1: 8.0, y1: 8.0 }, size: 6.0, font: "F".into(), bold: false, italic: false, color: [0, 0, 0], source, confidence };
        let mut n = Normal { width: 20.0, height: 20.0, lines: vec![], strokes: vec![], fills: vec![], images: vec![], links: vec![] };
        n.lines.push(Line { angle: 0.0, baseline: 8.0, bbox: BBox::default(), words: vec![word(Source::Ocr, 0.9)] });
        let img = overlay(&page, &n, 72);
        let at = |x: usize, y: usize| &img.pixels[(y * 20 + x) * 3..(y * 20 + x) * 3 + 3];
        assert_eq!(at(2, 2), OCR);
        assert_eq!(at(5, 5), [255, 255, 255], "adentro no se pinta");
        assert_eq!(color(Source::Native, 0.3), LOW);
        let png = img.to_png();
        assert!(png.starts_with(b"\x89PNG") && png.ends_with(&[0xAE, 0x42, 0x60, 0x82]));
    }
}

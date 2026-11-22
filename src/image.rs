//! Una imagen en grises: lo que produce el render de una superficie y lo que lee un OCR.

/// 8 bits por píxel, fila por fila, sin relleno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Gray {
    /// Como PGM binario (P5), el formato más simple que leen los motores de OCR.
    pub fn to_pgm(&self) -> Vec<u8> {
        let mut out = format!("P5\n{} {}\n255\n", self.width, self.height).into_bytes();
        out.extend_from_slice(&self.pixels);
        out
    }

    /// La imagen girada `q` cuartos de vuelta en sentido horario.
    pub fn rotate(&self, q: u32) -> Gray {
        let (w, h) = (self.width, self.height);
        let (nw, nh) = if q % 2 == 1 { (h, w) } else { (w, h) };
        let mut out = vec![0u8; nw * nh];
        for y in 0..h {
            for x in 0..w {
                let (nx, ny) = match q % 4 {
                    0 => (x, y),
                    1 => (h - 1 - y, x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (y, w - 1 - x),
                };
                out[ny * nw + nx] = self.pixels[y * w + x];
            }
        }
        Gray { width: nw, height: nh, pixels: out }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_round_trips_and_moves_pixels_clockwise() {
        let g = Gray { width: 3, height: 2, pixels: vec![1, 2, 3, 4, 5, 6] };
        assert_eq!(g.rotate(1).rotate(3), g);
        assert_eq!(g.rotate(1).pixels, vec![4, 1, 5, 2, 6, 3]);
        assert_eq!((g.rotate(1).width, g.rotate(1).height), (2, 3));
        assert!(g.to_pgm().starts_with(b"P5\n3 2\n255\n"));
    }
}

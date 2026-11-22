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

    /// Filtro de mediana 3×3: cada píxel toma la mediana de su vecindario. Los bordes copian el
    /// original.
    pub fn median3(&self) -> Gray {
        let (w, h) = (self.width, self.height);
        let mut out = self.pixels.clone();
        if w < 3 || h < 3 {
            return self.clone();
        }
        let mut win = [0u8; 9];
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let mut k = 0;
                for dy in 0..3 {
                    let row = (y + dy - 1) * w;
                    win[k..k + 3].copy_from_slice(&self.pixels[row + x - 1..row + x + 2]);
                    k += 3;
                }
                win.sort_unstable();
                out[y * w + x] = win[4];
            }
        }
        Gray { width: w, height: h, pixels: out }
    }

    /// Motas por píxel: manchas de hasta 3×3 píxeles, oscuras sobre claro o claras sobre
    /// oscuro, rodeadas por un anillo entero del otro tono. Es la firma del ruido de sal y
    /// pimienta, que al renderizar un escaneo de baja resolución a 300 dpi deja de ser de un píxel
    /// y pasa a ser de tres. Un punto de texto a 300 dpi ya es más grande que eso.
    pub fn speckle(&self) -> f64 {
        let (w, h) = (self.width, self.height);
        if w < 5 || h < 5 {
            return 0.0;
        }
        let px = |x: usize, y: usize| self.pixels[y * w + x] < 128;
        let mut lone = 0usize;
        for y in 2..h - 2 {
            for x in 2..w - 2 {
                let dark = px(x, y);
                let ring = (0..5).all(|i| px(x - 2 + i, y - 2) != dark && px(x - 2 + i, y + 2) != dark) && (1..4).all(|i| px(x - 2, y - 2 + i) != dark && px(x + 2, y - 2 + i) != dark);
                if ring {
                    lone += 1;
                }
            }
        }
        lone as f64 / ((w - 4) * (h - 4)) as f64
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

    #[test]
    fn the_median_removes_an_isolated_dot_and_speckle_counts_it() {
        let mut g = Gray { width: 9, height: 9, pixels: vec![255; 81] };
        assert_eq!(g.speckle(), 0.0);
        g.pixels[3 * 9 + 4] = 0;
        assert!(g.speckle() > 0.0);
        let m = g.median3();
        assert!(m.pixels.iter().all(|&p| p == 255));
        assert_eq!(m.speckle(), 0.0);
        // Una mota de 3×3 (sal y pimienta renderizada de 100 a 300 dpi) también cuenta.
        let mut b = Gray { width: 9, height: 9, pixels: vec![255; 81] };
        for (x, y) in [(3, 3), (4, 3), (5, 3), (3, 4), (4, 4), (5, 4), (3, 5), (4, 5), (5, 5)] {
            b.pixels[y * 9 + x] = 0;
        }
        assert!(b.speckle() > 0.0);
        // Un trazo largo no es una mota, y la mediana lo deja.
        let mut s = Gray { width: 9, height: 9, pixels: vec![255; 81] };
        for y in 0..9 {
            for x in 3..6 {
                s.pixels[y * 9 + x] = 0;
            }
        }
        assert_eq!(s.speckle(), 0.0);
        assert_eq!(s.median3().pixels[4 * 9 + 4], 0);
    }
}

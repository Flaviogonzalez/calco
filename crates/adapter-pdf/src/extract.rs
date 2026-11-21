//! Geometría cruda de una página con pdfium, en la forma de `ir::SurfaceGeometry`.
//!
//! pdfium da los glifos y objetos en el espacio de usuario del PDF (sin `/Rotate`, con el
//! origen de la MediaBox), pero el tamaño de página ya rotado. `Space` lleva todo al espacio
//! de visualización que define la IR.

use ir::{BBox, Fill, Glyph, ImageBox, LinkBox, SurfaceGeometry, RenderMode, Rgba, Stroke};
use pdfium_render::prelude::*;
use std::collections::HashMap;

/// Un trazo cuenta como raya o borde si es fino en alguna dirección (en puntos).
const THIN: f32 = 2.5;
/// Medio grosor que se le da a un tramo de línea de un path, en puntos.
const LINE: f32 = 0.25;
/// Margen para que los puntos de un path caigan en su caja, en puntos (el grosor del trazo).
const SLACK: f32 = 3.0;
/// Un relleno que cubre más que esto de la página es un fondo y no se guarda.
const BACKGROUND: f32 = 0.9;
/// Las imágenes se guardan entre estas proporciones de la página: más chicas son íconos o
/// adornos, más grandes son el escaneo de la página, que ya es la superficie.
const IMAGE_MIN: f32 = 0.005;
const IMAGE_MAX: f32 = 0.5;

/// Del espacio de usuario del PDF al de visualización: origen arriba a la izquierda de la
/// caja visible, `y` hacia abajo, con `/Rotate` aplicado en sentido horario.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Space {
    llx: f32,
    lly: f32,
    /// Tamaño de la caja visible antes de rotar.
    w: f32,
    h: f32,
    rotation: u16,
}

impl Space {
    pub(crate) fn new(visible: PdfRect, rotation: u16) -> Self {
        Space { llx: visible.left().value, lly: visible.bottom().value, w: visible.width().value, h: visible.height().value, rotation }
    }

    /// Tamaño visible (ancho, alto) después de rotar.
    pub(crate) fn size(&self) -> (f32, f32) {
        if self.rotation % 180 == 90 { (self.h, self.w) } else { (self.w, self.h) }
    }

    pub(crate) fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = (x - self.llx, y - self.lly);
        match self.rotation {
            90 => (y, x),
            180 => (self.w - x, y),
            270 => (self.h - y, self.w - x),
            _ => (x, self.h - y),
        }
    }

    pub(crate) fn rect(&self, r: &PdfRect) -> BBox {
        let (ax, ay) = self.point(r.left().value, r.bottom().value);
        let (bx, by) = self.point(r.right().value, r.top().value);
        round_box(BBox { x0: ax.min(bx), y0: ay.min(by), x1: ax.max(bx), y1: ay.max(by) })
    }
}

fn rotation_degrees(r: PdfPageRenderRotation) -> u16 {
    match r {
        PdfPageRenderRotation::None => 0,
        PdfPageRenderRotation::Degrees90 => 90,
        PdfPageRenderRotation::Degrees180 => 180,
        PdfPageRenderRotation::Degrees270 => 270,
    }
}

/// Lo que se sabe de un glifo por el objeto de texto que lo dibuja.
#[derive(Clone, Copy)]
struct FromObject {
    index: u32,
    mode: RenderMode,
}

struct Walk<'t> {
    space: Space,
    page_area: f32,
    text: &'t PdfPageText<'t>,
    next_object: u32,
    by_char: HashMap<i32, FromObject>,
    strokes: Vec<Stroke>,
    fills: Vec<Fill>,
    images: Vec<ImageBox>,
    /// Si se extraen los píxeles de las imágenes, el PNG de cada una por su índice.
    pixels: Option<Vec<(usize, Vec<u8>)>>,
}

fn rgba(c: Result<PdfColor, PdfiumError>) -> Option<Rgba> {
    c.ok().map(|k| [k.red(), k.green(), k.blue(), k.alpha()])
}

/// ¿El path es un rectángulo alineado a los ejes? Solo move/line y dos valores de x y de y.
fn is_axis_rect(p: &PdfPagePathObject) -> bool {
    let segs = p.segments();
    if segs.len() > 6 {
        return false;
    }
    let (mut xs, mut ys): (Vec<f32>, Vec<f32>) = (vec![], vec![]);
    for s in segs.iter() {
        if !matches!(s.segment_type(), PdfPathSegmentType::MoveTo | PdfPathSegmentType::LineTo) {
            return false;
        }
        for (v, out) in [(s.x().value, &mut xs), (s.y().value, &mut ys)] {
            if !out.iter().any(|o| (o - v).abs() < 0.01) {
                out.push(v);
            }
        }
    }
    xs.len() == 2 && ys.len() == 2
}

/// Cuántos valores distintos (a una centésima) hay.
fn distinct(vs: impl Iterator<Item = f32>) -> usize {
    let mut out: Vec<f32> = Vec::new();
    for v in vs {
        if !out.iter().any(|o| (o - v).abs() < 0.01) {
            out.push(v);
        }
    }
    out.len()
}

/// Los subtrayectos rectos de un path (sin curvas), con sus puntos en el espacio de usuario de
/// la página. Si los puntos transformados no caen en la caja que da pdfium (un path dentro de
/// un form con otra matriz), no se arriesga: ninguno.
fn subpaths(p: &PdfPagePathObject, bounds: &PdfRect) -> Vec<Vec<(f32, f32)>> {
    let Ok(m) = p.matrix() else { return vec![] };
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut curved = false;
    for s in p.segments().iter() {
        let (x, y) = m.apply_to_points(s.x(), s.y());
        let pt = (x.value, y.value);
        match s.segment_type() {
            PdfPathSegmentType::MoveTo => {
                if curved {
                    out.pop();
                }
                curved = false;
                out.push(vec![pt]);
            }
            PdfPathSegmentType::LineTo => match out.last_mut() {
                Some(sub) => sub.push(pt),
                None => out.push(vec![pt]),
            },
            _ => curved = true,
        }
        if s.is_close() && let Some(sub) = out.last_mut() && let Some(&first) = sub.first() {
            sub.push(first);
        }
    }
    if curved {
        out.pop();
    }
    let all: Vec<&(f32, f32)> = out.iter().flatten().collect();
    let fits = all.iter().all(|(x, y)| *x >= bounds.left().value - SLACK && *x <= bounds.right().value + SLACK && *y >= bounds.bottom().value - SLACK && *y <= bounds.top().value + SLACK);
    if fits { out.into_iter().filter(|s| s.len() >= 2).collect() } else { vec![] }
}

impl Walk<'_> {
    /// Recorre objetos, entrando en form XObjects a cualquier profundidad.
    fn visit(&mut self, obj: &PdfPageObject) {
        match obj {
            PdfPageObject::Text(t) => {
                let from = FromObject { index: self.next_object, mode: render_mode(t.render_mode()) };
                self.next_object += 1;
                if let Ok(chars) = t.chars(self.text) {
                    for c in chars.iter() {
                        self.by_char.insert(c.index() as i32, from);
                    }
                }
            }
            PdfPageObject::Path(p) => {
                let Ok(q) = p.bounds() else { return };
                let b = self.space.rect(&q.to_rect());
                let stroked = p.is_stroked().unwrap_or(false);
                let filled = !matches!(p.fill_mode(), Ok(PdfPathFillMode::None) | Err(_));
                let color = if stroked { rgba(p.stroke_color()) } else { rgba(p.fill_color()) };
                if b.height() <= THIN || b.width() <= THIN {
                    self.strokes.push(Stroke { bbox: b, horizontal: b.height() <= b.width(), filled: !stroked, color });
                } else if filled && b.area() < BACKGROUND * self.page_area && is_axis_rect(p) {
                    self.fills.push(Fill { bbox: b, color: rgba(p.fill_color()) });
                } else {
                    // Un path con varios subtrayectos: Excel y otros dibujan los bordes de una
                    // fila entera (rectángulos finos) o una grilla (líneas) como un solo objeto.
                    for pts in subpaths(p, &q.to_rect()) {
                        let pts: Vec<(f32, f32)> = pts.into_iter().map(|(x, y)| self.space.point(x, y)).collect();
                        let bb = round_box(BBox {
                            x0: pts.iter().map(|p| p.0).fold(f32::MAX, f32::min),
                            y0: pts.iter().map(|p| p.1).fold(f32::MAX, f32::min),
                            x1: pts.iter().map(|p| p.0).fold(f32::MIN, f32::max),
                            y1: pts.iter().map(|p| p.1).fold(f32::MIN, f32::max),
                        });
                        let rect = distinct(pts.iter().map(|p| p.0)) == 2 && distinct(pts.iter().map(|p| p.1)) == 2;
                        if rect && filled && (bb.height() <= THIN || bb.width() <= THIN) {
                            self.strokes.push(Stroke { bbox: bb, horizontal: bb.height() <= bb.width(), filled: true, color: rgba(p.fill_color()) });
                        } else if rect && filled && bb.area() < BACKGROUND * self.page_area {
                            self.fills.push(Fill { bbox: bb, color: rgba(p.fill_color()) });
                        } else if stroked {
                            // Cada tramo recto, horizontal o vertical, es un trazo.
                            for w in pts.windows(2) {
                                let ((ax, ay), (bx, by)) = (w[0], w[1]);
                                if (ax - bx).abs() < 0.01 || (ay - by).abs() < 0.01 {
                                    let seg = round_box(BBox { x0: ax.min(bx) - LINE, y0: ay.min(by) - LINE, x1: ax.max(bx) + LINE, y1: ay.max(by) + LINE });
                                    self.strokes.push(Stroke { bbox: seg, horizontal: seg.height() <= seg.width(), filled: false, color });
                                }
                            }
                        }
                    }
                }
            }
            PdfPageObject::Image(i) => {
                if let Ok(q) = i.bounds() {
                    let bbox = self.space.rect(&q.to_rect());
                    let share = bbox.area() / self.page_area;
                    if let Some(pixels) = &mut self.pixels
                        && (IMAGE_MIN..=IMAGE_MAX).contains(&share)
                        && let Some(png) = i.get_raw_bitmap().ok().and_then(|b| png(&b))
                    {
                        pixels.push((self.images.len(), png));
                    }
                    self.images.push(ImageBox { bbox, image: None });
                }
            }
            PdfPageObject::XObjectForm(form) => {
                for inner in form.iter() {
                    self.visit(&inner);
                }
            }
            _ => {}
        }
    }
}

fn render_mode(m: PdfPageTextRenderMode) -> RenderMode {
    use PdfPageTextRenderMode::*;
    match m {
        StrokedUnfilled => RenderMode::Stroke,
        FilledThenStroked => RenderMode::FillStroke,
        Invisible => RenderMode::Invisible,
        FilledUnstrokedClipping | StrokedUnfilledClipping | FilledThenStrokedClipping | InvisibleClipping => RenderMode::Clip,
        FilledUnstroked | Unknown => RenderMode::Fill,
    }
}

fn weight(w: PdfFontWeight) -> u16 {
    match w {
        PdfFontWeight::Weight100 => 100,
        PdfFontWeight::Weight200 => 200,
        PdfFontWeight::Weight300 => 300,
        PdfFontWeight::Weight400Normal => 400,
        PdfFontWeight::Weight500 => 500,
        PdfFontWeight::Weight600 => 600,
        PdfFontWeight::Weight700Bold => 700,
        PdfFontWeight::Weight800 => 800,
        PdfFontWeight::Weight900 => 900,
        PdfFontWeight::Custom(n) => n.min(u16::MAX as u32) as u16,
    }
}

/// Redondea a centésimas de punto: más precisión no existe en la práctica y agranda la IR.
fn r2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn round_box(b: BBox) -> BBox {
    BBox { x0: r2(b.x0), y0: r2(b.y0), x1: r2(b.x1), y1: r2(b.y1) }
}

/// Ángulo de pdfium (grados, horario en el espacio de usuario) llevado al de visualización,
/// redondeado a décimas y en [0, 360).
fn display_angle(pdfium_degrees: f32, rotation: u16) -> f32 {
    let a = (pdfium_degrees + rotation as f32).rem_euclid(360.0);
    let a = (a * 10.0).round() / 10.0;
    if a >= 360.0 { 0.0 } else { a }
}

/// Los píxeles de una imagen como PNG: RGB, o gris si la imagen es gris.
fn png(b: &PdfBitmap) -> Option<Vec<u8>> {
    let (w, h) = (b.width() as usize, b.height() as usize);
    let raw = b.as_raw_bytes();
    let stride = raw.len().checked_div(h)?;
    let (channels, color) = match b.format().ok()? {
        PdfBitmapFormat::Gray => (1, png::ColorType::Grayscale),
        PdfBitmapFormat::BGR => (3, png::ColorType::Rgb),
        _ => (4, png::ColorType::Rgb),
    };
    if w == 0 || h == 0 || stride < w * channels {
        return None;
    }
    let mut data = Vec::with_capacity(w * h * 3);
    for row in raw.chunks_exact(stride).take(h) {
        let row = &row[..w * channels];
        match channels {
            1 => data.extend_from_slice(row),
            _ => data.extend(row.chunks_exact(channels).flat_map(|p| [p[2], p[1], p[0]])),
        }
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(color);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().ok()?.write_image_data(&data).ok()?;
    Some(out)
}

/// La geometría cruda y el PNG de cada imagen guardable, por su índice en `images`.
pub type Extracted = (SurfaceGeometry, Vec<(usize, Vec<u8>)>);

/// La geometría cruda de la página.
pub fn extract(page: &PdfPage) -> Result<SurfaceGeometry, PdfiumError> {
    walk(page, false, &[]).map(|(g, _)| g)
}

/// La geometría cruda con los vínculos de la página (leídos con lopdf, ver `links`) y, por
/// índice en `images`, el PNG de cada imagen que no es ni un adorno ni el escaneo de la
/// página entera.
pub fn extract_with_images(page: &PdfPage, links: &[crate::links::Link]) -> Result<Extracted, PdfiumError> {
    walk(page, true, links)
}

fn walk(page: &PdfPage, with_pixels: bool, links: &[crate::links::Link]) -> Result<Extracted, PdfiumError> {
    let rotation = rotation_degrees(page.rotation()?);
    let visible = page.boundaries().crop().or_else(|_| page.boundaries().media())?.bounds;
    let space = Space::new(visible, rotation);
    let (width, height) = space.size();

    let text = page.text()?;
    let mut walk = Walk {
        space,
        page_area: width * height,
        text: &text,
        next_object: 0,
        by_char: HashMap::new(),
        strokes: vec![],
        fills: vec![],
        images: vec![],
        pixels: with_pixels.then(Vec::new),
    };
    for obj in page.objects().iter() {
        walk.visit(&obj);
    }

    let mut g = SurfaceGeometry::new(r2(width), r2(height));
    g.rotation = rotation;
    g.text_objects = walk.next_object;
    for c in text.chars().iter() {
        // Los espacios y saltos que pdfium inventa por heurística no están en el PDF.
        if c.is_generated().unwrap_or(false) {
            continue;
        }
        let Some(ch) = c.unicode_string() else { continue };
        // Los espacios reales sí quedan: el PDF los dibuja y separan palabras.
        if ch == "\r" || ch == "\n" {
            continue;
        }
        let Ok(r) = c.loose_bounds() else { continue };
        let bbox = space.rect(&r);
        let origin = c.origin().map(|(x, y)| space.point(x.value, y.value)).map(|(x, y)| (r2(x), r2(y))).unwrap_or((bbox.x0, bbox.y1));
        let from = walk.by_char.get(&(c.index() as i32)).copied();
        g.glyphs.push(Glyph {
            text: ch,
            bbox,
            origin,
            size: r2(c.scaled_font_size().value),
            font: c.font_name(),
            weight: c.font_weight().map(weight),
            italic: c.font_is_italic(),
            angle: display_angle(c.angle_degrees().unwrap_or(0.0), rotation),
            render_mode: from.map_or(RenderMode::Fill, |f| f.mode),
            color: rgba(c.fill_color()),
            object: from.map(|f| f.index),
            confidence: None,
        });
    }
    crate::gid::repair(&mut g);
    g.strokes = walk.strokes;
    g.fills = walk.fills;
    g.images = walk.images;
    for ([x0, y0, x1, y1], uri) in links {
        let r = PdfRect::new_from_values(*y0, *x0, *y1, *x1);
        g.links.push(LinkBox { bbox: space.rect(&r), uri: uri.clone() });
    }
    Ok((g, walk.pixels.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(llx: f32, lly: f32, w: f32, h: f32, rotation: u16) -> Space {
        Space::new(PdfRect::new_from_values(lly, llx, lly + h, llx + w), rotation)
    }

    #[test]
    fn unrotated_flips_y_and_removes_box_offset() {
        let s = space(10.0, 20.0, 100.0, 200.0, 0);
        assert_eq!(s.size(), (100.0, 200.0));
        assert_eq!(s.point(10.0, 220.0), (0.0, 0.0), "esquina superior izquierda");
        assert_eq!(s.point(110.0, 20.0), (100.0, 200.0), "esquina inferior derecha");
    }

    #[test]
    fn rotate_90_turns_portrait_media_into_landscape() {
        // MediaBox vertical; /Rotate 90 la muestra apaisada.
        let s = space(0.0, 0.0, 595.0, 842.0, 90);
        assert_eq!(s.size(), (842.0, 595.0));
        // La esquina inferior izquierda del espacio de usuario queda arriba a la izquierda.
        assert_eq!(s.point(0.0, 0.0), (0.0, 0.0));
        // La superior izquierda gira a la superior derecha.
        assert_eq!(s.point(0.0, 842.0), (842.0, 0.0));
    }

    #[test]
    fn rotate_180_and_270_keep_corners_inside_page() {
        for rot in [180, 270] {
            let s = space(0.0, 0.0, 595.0, 842.0, rot);
            let (w, h) = s.size();
            for (x, y) in [(0.0, 0.0), (595.0, 0.0), (0.0, 842.0), (595.0, 842.0)] {
                let (a, b) = s.point(x, y);
                assert!((0.0..=w).contains(&a) && (0.0..=h).contains(&b), "rot {rot}: ({x},{y}) → ({a},{b})");
            }
        }
    }

    #[test]
    fn landscape_text_drawn_at_270_reads_horizontally_after_rotate_90() {
        assert_eq!(display_angle(270.0, 90), 0.0);
        assert_eq!(display_angle(0.0, 0), 0.0);
        assert_eq!(display_angle(-0.04, 0), 0.0);
        assert_eq!(display_angle(20.0, 0), 20.0);
    }
}

//! Cada hoja como imágenes anidadas, del segmento más grande al más chico: la hoja, sus
//! estilos (el formato de cada palabra, los trazos por grosor y los rellenos), lo que leyó
//! cada estrategia, las regiones, los bloques de cada región y las celdas de cada tabla,
//! más cada intento de tabla por canales. Todo recortado de la hoja renderizada y con lo que
//! se detectó dibujado encima; un `index.html` las anida con los hallazgos de cada hoja.
//!
//! El debugger no sabe renderizar un formato: recibe un [`Renderer`] (el engine le pasa el de
//! pdfium).

use crate::{Finding, Level, Subject};
use ir::BBox;
use layout::inspect::{Inspection, ProposalGeometry};
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

/// Una imagen RGB de 8 bits, fila por fila.
#[derive(Clone)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Renderiza la superficie `surface` (desde 0) de un documento, en puntos × `scale`.
pub trait Renderer {
    fn render(&self, subject: &Subject, surface: u32, scale: f32) -> Result<Raster, String>;
}

type Rgb = [u8; 3];
const REGION: Rgb = [150, 150, 150];
const FRAME: Rgb = [230, 120, 0];
const TABLE: Rgb = [0, 150, 60];
const CELL: Rgb = [120, 200, 140];
const HEAD: Rgb = [200, 150, 0];
const PARAGRAPH: Rgb = [40, 90, 220];
const HEADING: Rgb = [150, 40, 200];
const STROKE: Rgb = [220, 30, 30];
const GUTTER: Rgb = [0, 160, 230];
const OTHER: Rgb = [90, 90, 90];
const UNDERLINE: Rgb = [220, 30, 30];
const HIGHLIGHT: Rgb = [255, 160, 0];
const INK: Rgb = [170, 0, 200];
const BOLD: Rgb = [40, 90, 220];
const ITALIC: Rgb = [0, 150, 60];
const THIN: Rgb = [0, 170, 230];
const WHITE: Rgb = [255, 0, 170];
const FILL: Rgb = [0, 130, 130];

/// Qué significa cada color de `estilos.png`.
const STYLE_LEGEND: &str = "estilos: rojo debajo = subrayado, rojo encima = tachado, naranja = resaltado, violeta = texto de color (más grueso si es blanco), azul = negrita, verde = cursiva · trazos: celeste < 1 pt, rojo ≥ 1 pt, magenta = blanco · rellenos: verde azulado = de color, magenta = blanco";

impl Raster {
    fn px(&self, x: i64, y: i64) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.width as i64 && y < self.height as i64).then(|| (y as usize * self.width as usize + x as usize) * 3)
    }

    /// Mezcla `color` con `alpha` (0 a 1) en el rectángulo de píxeles [x0, x1) × [y0, y1).
    fn fill(&mut self, (x0, y0, x1, y1): (i64, i64, i64, i64), color: Rgb, alpha: f32) {
        for y in y0.max(0)..y1.min(self.height as i64) {
            for x in x0.max(0)..x1.min(self.width as i64) {
                if let Some(i) = self.px(x, y) {
                    for (p, c) in self.pixels[i..i + 3].iter_mut().zip(color) {
                        *p = (*p as f32 * (1.0 - alpha) + c as f32 * alpha).round() as u8;
                    }
                }
            }
        }
    }

    /// El borde de un rectángulo de píxeles, de `thick` píxeles.
    fn frame(&mut self, (x0, y0, x1, y1): (i64, i64, i64, i64), color: Rgb, thick: i64) {
        self.fill((x0, y0, x1, y0 + thick), color, 1.0);
        self.fill((x0, y1 - thick, x1, y1), color, 1.0);
        self.fill((x0, y0, x0 + thick, y1), color, 1.0);
        self.fill((x1 - thick, y0, x1, y1), color, 1.0);
    }

    /// La parte [x0, x1) × [y0, y1) de la imagen.
    fn crop(&self, (x0, y0, x1, y1): (i64, i64, i64, i64)) -> Raster {
        let (x0, y0) = (x0.clamp(0, self.width as i64), y0.clamp(0, self.height as i64));
        let (x1, y1) = (x1.clamp(x0, self.width as i64), y1.clamp(y0, self.height as i64));
        let (w, h) = ((x1 - x0).max(1) as usize, (y1 - y0).max(1) as usize);
        let mut pixels = vec![255u8; w * h * 3];
        for y in 0..(y1 - y0) as usize {
            for x in 0..(x1 - x0) as usize {
                if let Some(i) = self.px(x0 + x as i64, y0 + y as i64) {
                    pixels[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&self.pixels[i..i + 3]);
                }
            }
        }
        Raster { width: w as u32, height: h as u32, pixels }
    }

    fn png(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, self.width, self.height);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(io::Error::other)?;
        w.write_image_data(&self.pixels).map_err(io::Error::other)?;
        drop(w);
        Ok(out)
    }
}

/// Una caja en puntos, en píxeles a `scale`, con `pad` puntos alrededor.
fn pixels(b: BBox, scale: f32, pad: f32) -> (i64, i64, i64, i64) {
    let p = |v: f32| (v * scale).round() as i64;
    (p(b.x0 - pad), p(b.y0 - pad), p(b.x1 + pad), p(b.y1 + pad))
}

fn color_of(kind: &str) -> Rgb {
    match kind {
        "tabla" => TABLE,
        "párrafo" => PARAGRAPH,
        "encabezado" => HEADING,
        _ => OTHER,
    }
}

/// Dibuja una propuesta sobre la hoja: los trazos, cada bloque con el color de su tipo y, en
/// las tablas, los bordes de columna y la caja de cada celda (amarilla en la cabecera).
fn draw_proposal(img: &mut Raster, g: &ProposalGeometry, strokes: &[ir::Stroke], scale: f32) {
    for s in strokes {
        img.fill(pixels(s.bbox, scale, 0.3), STROKE, 0.5);
    }
    for p in g.parts.iter().filter(|p| p.table.is_some()) {
        let r = pixels(p.bbox, scale, 0.5);
        img.fill(r, if p.head { HEAD } else { CELL }, 0.15);
        img.frame(r, if p.head { HEAD } else { CELL }, 1);
    }
    for t in &g.tables {
        for &x in &t.edges {
            let (x0, y0, _, y1) = pixels(BBox { x0: x, x1: x, ..t.bbox }, scale, 0.0);
            img.fill((x0 - 1, y0, x0 + 1, y1), TABLE, 0.8);
        }
    }
    for (b, kind, _) in &g.blocks {
        img.frame(pixels(*b, scale, 1.5), color_of(kind), 2);
    }
}

/// Un color que se lee como negro (`#231f20`, el negro de imprenta, también).
fn near_black(hex: &str) -> bool {
    let c = |i: usize| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    c(1) < 64 && c(3) < 64 && c(5) < 64
}

fn is_white(hex: &str) -> bool {
    hex.eq_ignore_ascii_case("#ffffff")
}

/// Dibuja los estilos de la hoja: el formato que Layout le leyó a cada palabra, los trazos por
/// grosor y color, y los rellenos.
fn draw_styles(img: &mut Raster, i: &Inspection, g: &ir::SurfaceGeometry, scale: f32) {
    for f in &g.fills {
        let white = f.color.is_some_and(|c| c[0] > 240 && c[1] > 240 && c[2] > 240);
        let r = pixels(f.bbox, scale, 0.0);
        img.fill(r, if white { WHITE } else { FILL }, 0.12);
        img.frame(r, if white { WHITE } else { FILL }, 1);
    }
    for s in &g.strokes {
        let width = if s.horizontal { s.bbox.height() } else { s.bbox.width() };
        let white = s.color.is_some_and(|c| c[0] > 240 && c[1] > 240 && c[2] > 240);
        let color = if white { WHITE } else if width < 1.0 { THIN } else { STROKE };
        img.fill(pixels(s.bbox, scale, 0.4), color, 0.8);
    }
    for w in i.lines.iter().flat_map(|l| l.words.iter()) {
        let f = &w.format;
        let (x0, y0, x1, y1) = pixels(w.bbox, scale, 0.5);
        if f.highlight.is_some() {
            img.fill((x0, y0, x1, y1), HIGHLIGHT, 0.35);
        }
        if f.bold {
            img.frame((x0, y0, x1, y1), BOLD, 1);
        }
        if f.italic {
            img.frame((x0 - 2, y0 - 2, x1 + 2, y1 + 2), ITALIC, 1);
        }
        if !near_black(&f.color) {
            img.frame((x0 - 4, y0 - 4, x1 + 4, y1 + 4), INK, if is_white(&f.color) { 3 } else { 1 });
        }
        if f.underline {
            img.fill((x0, y1 + 2, x1, y1 + 5), UNDERLINE, 1.0);
        }
        if f.strike {
            let mid = (y0 + y1) / 2;
            img.fill((x0, mid - 1, x1, mid + 2), UNDERLINE, 1.0);
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn short(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n { format!("{t}…") } else { t }
}

/// Escribe las imágenes de las hojas de `subject` en `dir` y devuelve el HTML de su sección
/// del índice (con rutas relativas a `dir`).
pub struct Writer<'a> {
    pub dir: &'a Path,
    pub renderer: &'a dyn Renderer,
    /// Píxeles por punto.
    pub scale: f32,
}

impl Writer<'_> {
    fn save(&self, rel: &Path, img: &Raster) -> io::Result<String> {
        let path = self.dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, img.png()?)?;
        Ok(rel.to_string_lossy().replace('\\', "/"))
    }

    fn img(src: &str, caption: &str) -> String {
        format!("<figure><a href=\"{src}\"><img loading=\"lazy\" src=\"{src}\"></a><figcaption>{}</figcaption></figure>", esc(caption))
    }

    /// La sección de un documento: una entrada por hoja.
    pub fn document(&self, subject: &Subject, findings: &[Finding]) -> io::Result<String> {
        let slug = subject.document_hash.to_string().chars().take(16).collect::<String>();
        let name = subject.provenance.as_deref().map_or(slug.clone(), |p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string());
        let mut html = format!("<section><h2>{}</h2><p class=\"hash\">{}</p>", esc(&name), subject.document_hash);
        for page in subject.pages() {
            let Some(i) = subject.inspection(page) else { continue };
            let Some(g) = subject.geometry(page) else { continue };
            let base = PathBuf::from(&slug).join(format!("p{page:03}"));
            match self.renderer.render(subject, page - 1, self.scale) {
                Ok(raster) => html.push_str(&self.page(&base, page, &raster, i, g, findings)?),
                Err(e) => {
                    let _ = write!(html, "<details><summary>Hoja {page}: no se pudo renderizar ({})</summary></details>", esc(&e));
                }
            }
        }
        html.push_str("</section>");
        Ok(html)
    }

    fn page(&self, base: &Path, page: u32, raster: &Raster, i: &Inspection, g: &ir::SurfaceGeometry, findings: &[Finding]) -> io::Result<String> {
        let s = self.scale;
        let strokes = &g.strokes[..];
        let winner = i.strategies.iter().find(|x| x.name == i.winner);
        let verdict = serde_json::to_value(&i.verdict).ok().and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(String::from)).unwrap_or_default();
        let mut html = String::new();
        let warns = findings.iter().filter(|f| f.page == Some(page) && f.level >= Level::Warn).count();
        let _ = write!(html, "<details><summary>Hoja {page} · gana <b>{}</b> ({verdict}) · {warns} avisos</summary><div class=\"row\">", esc(&i.winner));
        html.push_str(&Self::img(&self.save(&base.join("hoja.png"), raster)?, "la hoja"));
        if let Some(w) = winner {
            let mut img = raster.clone();
            draw_proposal(&mut img, &w.geometry, strokes, s);
            html.push_str(&Self::img(&self.save(&base.join("leida.png"), &img)?, &format!("lo que leyó {}", w.name)));
        }
        let mut img = raster.clone();
        draw_styles(&mut img, i, g, s);
        html.push_str(&Self::img(&self.save(&base.join("estilos.png"), &img)?, STYLE_LEGEND));
        html.push_str("</div>");

        // Cada estrategia distinta, con sus faltas.
        html.push_str("<details><summary>Estrategias</summary><div class=\"row\">");
        for st in i.strategies.iter().filter(|x| x.same_as.is_none()) {
            let mut img = raster.clone();
            draw_proposal(&mut img, &st.geometry, strokes, s);
            let faults: Vec<String> = st.criteria.iter().filter(|c| c.faults > 0).map(|c| format!("{} {}", c.name, c.faults)).collect();
            let same: Vec<&str> = i.strategies.iter().filter(|x| x.same_as.as_deref() == Some(&st.name)).map(|x| x.name.as_str()).collect();
            let caption = format!("{}{} · {}", st.name, if same.is_empty() { String::new() } else { format!(" (= {})", same.join(", ")) }, if faults.is_empty() { "sin faltas".into() } else { faults.join(", ") });
            html.push_str(&Self::img(&self.save(&base.join("estrategias").join(format!("{}.png", st.name)), &img)?, &caption));
        }
        html.push_str("</div></details>");

        // Segmentos: las regiones de la segmentación de la ganadora, sus bloques y las celdas.
        if let Some(w) = winner {
            let seg = if i.winner.starts_with("lattice") { &i.grid_segmentation } else { &i.segmentation };
            let mut lit = raster.clone();
            draw_proposal(&mut lit, &w.geometry, strokes, s);
            let inside = |c: &BBox, b: &BBox| {
                let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
                c.x0 <= x && x <= c.x1 && c.y0 <= y && y <= c.y1
            };
            let _ = write!(html, "<details><summary>Segmentos ({} regiones)</summary>", seg.regions.len());
            let mut placed = vec![false; w.geometry.blocks.len()];
            for (k, r) in seg.regions.iter().enumerate() {
                let rdir = base.join("segmentos").join(format!("r{:02}", k + 1));
                let mut img = lit.crop(pixels(r.cell, s, 2.0));
                img.frame((0, 0, img.width as i64, img.height as i64), REGION, 2);
                let mut region_html = Self::img(&self.save(&rdir.join("region.png"), &img)?, &format!("región {} · {} marcos", k + 1, r.frames.len()));
                for f in &r.frames {
                    let mut fi = lit.crop(pixels(f.bbox, s, 2.0));
                    fi.frame((0, 0, fi.width as i64, fi.height as i64), FRAME, 2);
                    let n = region_html.matches("marco ").count() + 1;
                    region_html.push_str(&Self::img(&self.save(&rdir.join(format!("marco{n:02}.png")), &fi)?, &format!("marco {n}: {}", short(f.lines.first().map_or("", String::as_str), 60))));
                }
                let mut blocks_html = String::new();
                for (j, (b, kind, text)) in w.geometry.blocks.iter().enumerate() {
                    if placed[j] || !inside(&r.cell, b) {
                        continue;
                    }
                    placed[j] = true;
                    blocks_html.push_str(&self.block(&rdir, j, *b, kind, text, &lit, &w.geometry)?);
                }
                let _ = write!(html, "<details><summary>Región {} — {}</summary><div class=\"row\">{region_html}</div>{blocks_html}</details>", k + 1, esc(&short(r.lines.first().map_or("", String::as_str), 80)));
            }
            // Lo que no cae en ninguna región (rayas, figuras de borde).
            let rest: Vec<usize> = (0..placed.len()).filter(|&j| !placed[j]).collect();
            if !rest.is_empty() {
                let rdir = base.join("segmentos").join("fuera");
                let mut blocks_html = String::new();
                for j in rest {
                    let (b, kind, text) = &w.geometry.blocks[j];
                    blocks_html.push_str(&self.block(&rdir, j, *b, kind, text, &lit, &w.geometry)?);
                }
                let _ = write!(html, "<details><summary>Fuera de las regiones</summary>{blocks_html}</details>");
            }
            html.push_str("</details>");
        }

        // Los intentos de tabla por canales en blanco.
        if !i.stream.is_empty() {
            html.push_str("<details><summary>Intentos de stream</summary><div class=\"row\">");
            for (k, a) in i.stream.iter().enumerate() {
                let x0 = a.gutters.first().map_or(a.bbox.x0, |g| g.0.min(a.bbox.x0));
                let x1 = a.gutters.last().map_or(a.bbox.x1, |g| g.1.max(a.bbox.x1));
                let area = BBox { x0, x1, ..a.bbox };
                let mut img = raster.clone();
                for g in &a.gutters {
                    let (gx0, gy0, gx1, gy1) = pixels(BBox { x0: g.0, x1: g.1, ..a.bbox }, s, 0.0);
                    img.fill((gx0, gy0, gx1.max(gx0 + 1), gy1), GUTTER, 0.35);
                }
                let crop = img.crop(pixels(area, s, 3.0));
                html.push_str(&Self::img(&self.save(&base.join("stream").join(format!("intento{:02}.png", k + 1)), &crop)?, &format!("{} · {}", short(&a.first, 50), a.outcome)));
            }
            html.push_str("</div></details>");
        }

        // Los hallazgos de la hoja.
        let lines: Vec<String> = findings.iter().filter(|f| f.page == Some(page)).map(|f| format!("{:<5} {}/{}: {}", format!("{:?}", f.level).to_lowercase(), f.probe, f.kind, f.message)).collect();
        let _ = write!(html, "<details><summary>Hallazgos ({})</summary><pre>{}</pre></details></details>", lines.len(), esc(&lines.join("\n")));
        Ok(html)
    }

    /// Un bloque recortado; si es tabla, también cada celda.
    #[allow(clippy::too_many_arguments)]
    fn block(&self, rdir: &Path, j: usize, b: BBox, kind: &str, text: &str, lit: &Raster, g: &ProposalGeometry) -> io::Result<String> {
        let s = self.scale;
        let name = format!("b{:02}-{}", j + 1, kind.replace('á', "a").replace('í', "i"));
        let img = lit.crop(pixels(b, s, 3.0));
        let fig = Self::img(&self.save(&rdir.join(format!("{name}.png")), &img)?, &short(text, 120));
        let Some(t) = g.tables.iter().position(|t| t.bbox == b).filter(|_| kind == "tabla") else {
            return Ok(format!("<details><summary>{kind}: {}</summary>{fig}</details>", esc(&short(text, 80))));
        };
        // Las celdas, por fila: el número de fila es único en la propuesta; acá va desde 1.
        let mut rows: Vec<usize> = g.parts.iter().filter(|p| p.table == Some(t)).filter_map(|p| p.row).collect();
        rows.sort_unstable();
        rows.dedup();
        let mut cells = String::from("<div class=\"cells\">");
        for (r, id) in rows.iter().enumerate() {
            let mut parts: Vec<_> = g.parts.iter().filter(|p| p.table == Some(t) && p.row == Some(*id)).collect();
            parts.sort_by_key(|p| p.col.map_or(0, |c| c.0));
            cells.push_str("<div class=\"row\">");
            for p in parts {
                let (c, span) = p.col.unwrap_or((0, 1));
                let img = lit.crop(pixels(p.bbox, s, 2.0));
                let tag = format!("{}f{:02}-c{c}{}", if p.head { "h-" } else { "" }, r + 1, if span > 1 { format!("x{span}") } else { String::new() });
                let src = self.save(&rdir.join(&name).join(format!("{tag}.png")), &img)?;
                let _ = write!(cells, "<figure class=\"cell\"><img loading=\"lazy\" src=\"{src}\"><figcaption>{tag}: {}</figcaption></figure>", esc(&short(&p.text, 40)));
            }
            cells.push_str("</div>");
        }
        cells.push_str("</div>");
        Ok(format!("<details><summary>tabla de {} columnas, {} filas: {}</summary>{fig}<details><summary>Celdas</summary>{cells}</details></details>", g.tables[t].edges.len().saturating_sub(1), rows.len(), esc(&short(text, 80))))
    }
}

/// El índice: las secciones de los documentos con su estilo, y la leyenda de colores.
pub fn index(sections: &[String]) -> String {
    let legend = [("región", REGION), ("marco", FRAME), ("tabla y bordes de columna", TABLE), ("celda", CELL), ("cabecera", HEAD), ("párrafo", PARAGRAPH), ("encabezado", HEADING), ("trazo", STROKE), ("canal de stream", GUTTER)]
        .iter()
        .map(|(n, c)| format!("<span><i style=\"background:rgb({},{},{})\"></i>{n}</span>", c[0], c[1], c[2]))
        .collect::<String>();
    format!(
        "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Debug visual</title><style>\
body{{font:14px system-ui,sans-serif;margin:16px;background:#fafafa;color:#222}}\
details{{margin:4px 0 4px 14px}}summary{{cursor:pointer;padding:2px 0}}\
.row{{display:flex;flex-wrap:wrap;gap:10px;align-items:flex-start}}\
figure{{margin:4px;background:#fff;border:1px solid #ddd;padding:4px;max-width:100%}}\
figure img{{max-width:min(560px,100%);display:block}}.cell img{{max-width:220px}}\
figcaption{{font-size:12px;color:#555;max-width:560px}}pre{{white-space:pre-wrap;font-size:12px}}\
.legend span{{margin-right:12px}}.legend i{{display:inline-block;width:12px;height:12px;margin-right:4px;vertical-align:middle}}\
.hash{{color:#888;font-size:12px}}</style></head><body><h1>Debug visual</h1><p class=\"legend\">{legend}</p>{}</body></html>",
        sections.join("\n")
    )
}

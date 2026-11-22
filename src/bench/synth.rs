//! El conjunto sintético: PDFs generados desde un texto conocido, con cada patología que
//! sabemos manejar. Como la verdad es exacta, mide precisión por carácter y por importe, cosa que
//! el corpus real no permite.
//!
//! Cada caso escribe `<nombre>.pdf` y `<nombre>.truth.txt`, en el que hay una línea de texto
//! por cada línea de la página.

use crate::image::Gray;
use crate::pdf::{Doc, Pdfium};
use std::io::Write;
use std::path::Path;

/// Tamaño A4 en puntos.
const W: f32 = 595.0;
const H: f32 = 842.0;
const SIZE: f32 = 10.0;
const LEADING: f32 = 16.0;
/// Resolución de los escaneos simulados.
const SCAN_DPI: u32 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// Texto nativo, una línea por objeto de texto.
    Native,
    /// Cada glifo en su propio objeto, sin espacios: las palabras salen de la geometría.
    Loose,
    /// La página como imagen: hay que leerla.
    Scan,
    /// El escaneo girado un cuarto de vuelta en sentido horario: el texto baja.
    ScanRotated,
    /// El escaneo girado un cuarto de vuelta en sentido antihorario: el texto sube.
    ScanRotatedLeft,
    /// Escaneo con una capa de OCR previo invisible encima (modo de render 3).
    ScanWithInvisibleText,
    /// Escaneo malo: 100 dpi y 3% de píxeles con ruido. El caso que separa un modelo de OCR de
    /// otro.
    ScanNoisy,
}

pub const CASES: [(Case, &str); 7] = [
    (Case::Native, "nativo"),
    (Case::Loose, "glifos-sueltos"),
    (Case::Scan, "escaneo"),
    (Case::ScanRotated, "escaneo-girado"),
    (Case::ScanRotatedLeft, "escaneo-girado-izquierda"),
    (Case::ScanWithInvisibleText, "escaneo-con-ocr-previo"),
    (Case::ScanNoisy, "escaneo-ruidoso"),
];

/// Genera los casos en `dir`, `pages` páginas cada uno, con el texto que sale de `seed`.
pub fn generate(dir: &Path, pdfium: &Pdfium, pages: usize, seed: u64) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let texts: Vec<Vec<String>> = (0..pages).map(|p| balance_page(seed.wrapping_add(p as u64))).collect();
    let mut written = Vec::new();
    for (case, name) in CASES {
        let mut page_contents = Vec::new();
        for lines in &texts {
            page_contents.push(match case {
                Case::Native => PageContent::Text(native_content(lines, false), W, H),
                Case::Loose => PageContent::Text(loose_content(lines), W, H),
                Case::ScanNoisy => PageContent::Image(noisy(render_native(pdfium, lines, 100)?, seed), W, H, None),
                Case::Scan | Case::ScanRotated | Case::ScanRotatedLeft | Case::ScanWithInvisibleText => {
                    let gray = render_native(pdfium, lines, SCAN_DPI)?;
                    match case {
                        Case::Scan => PageContent::Image(gray, W, H, None),
                        Case::ScanRotated => PageContent::Image(gray.rotate(1), H, W, None),
                        Case::ScanRotatedLeft => PageContent::Image(gray.rotate(3), H, W, None),
                        _ => PageContent::Image(gray, W, H, Some(native_content(lines, true))),
                    }
                }
            });
        }
        let pdf = build(&page_contents);
        std::fs::write(dir.join(format!("{name}.pdf")), pdf).map_err(|e| e.to_string())?;
        let truth: Vec<String> = texts.iter().map(|l| l.join("\n")).collect();
        std::fs::write(dir.join(format!("{name}.truth.txt")), truth.join("\n\u{c}\n")).map_err(|e| e.to_string())?;
        written.push(format!("{name}.pdf"));
    }
    Ok(written)
}

/// Un generador congruencial: el mismo `seed` da siempre el mismo texto.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.next() as usize % xs.len()]
    }
}

const ITEMS: [&str; 24] = [
    "Caja y bancos",
    "Inversiones temporarias",
    "Créditos por ventas",
    "Otros créditos",
    "Bienes de cambio",
    "Bienes de uso",
    "Activos intangibles",
    "Deudas comerciales",
    "Préstamos bancarios",
    "Remuneraciones y cargas sociales",
    "Cargas fiscales",
    "Anticipos de clientes",
    "Previsiones",
    "Capital social",
    "Ajuste de capital",
    "Reserva legal",
    "Resultados no asignados",
    "Ventas netas",
    "Costo de mercaderías vendidas",
    "Gastos de comercialización",
    "Gastos de administración",
    "Resultados financieros",
    "Impuesto a las ganancias",
    "Otros ingresos y egresos",
];
const HEADINGS: [&str; 6] = ["ESTADO DE SITUACIÓN PATRIMONIAL", "ESTADO DE RESULTADOS", "NOTAS A LOS ESTADOS CONTABLES", "ACTIVO CORRIENTE", "PASIVO NO CORRIENTE", "PATRIMONIO NETO"];
const PROSE: [&str; 12] = ["los", "estados", "contables", "fueron", "preparados", "conforme", "normas", "profesionales", "vigentes", "en", "moneda", "homogénea"];

fn amount(r: &mut Lcg) -> String {
    let n = 1_000 + r.next() % 900_000_000;
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    if r.next().is_multiple_of(5) { format!("({out})") } else { out }
}

/// Una página con forma de balance: títulos, renglones con dos importes y algo de prosa.
pub fn balance_page(seed: u64) -> Vec<String> {
    let mut r = Lcg(seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut lines = vec![r.pick(&HEADINGS).to_string(), format!("Ejercicio finalizado el 31 de diciembre de {}", 2015 + r.next() % 11)];
    while lines.len() < 40 {
        match r.next() % 6 {
            0 => lines.push(r.pick(&HEADINGS).to_string()),
            1 => lines.push((0..9).map(|_| r.pick(&PROSE)).collect::<Vec<_>>().join(" ")),
            _ => lines.push(format!("{} {} {}", r.pick(&ITEMS), amount(&mut r), amount(&mut r))),
        }
    }
    lines
}

/// Una cadena de PDF en WinAnsi: lo que no es ASCII va en octal (las vocales con tilde y la ñ
/// tienen el mismo código en Latin-1).
fn pdf_string(s: &str) -> String {
    let mut out = String::from("(");
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii() => out.push(c),
            c if (c as u32) < 256 => out.push_str(&format!("\\{:03o}", c as u32)),
            _ => out.push('?'),
        }
    }
    out.push(')');
    out
}

fn native_content(lines: &[String], invisible: bool) -> String {
    let mode = if invisible { "3 Tr " } else { "" };
    lines.iter().enumerate().map(|(i, l)| format!("BT {mode}/F1 {SIZE} Tf 50 {} Td {} Tj ET\n", H - 60.0 - i as f32 * LEADING, pdf_string(l))).collect()
}

/// El avance de un carácter en Helvetica (métricas AFM, en milésimas de em). Las vocales con
/// tilde y la ñ avanzan como su letra base.
fn advance(c: char) -> f32 {
    let base = match c {
        'á' => 'a',
        'é' => 'e',
        'í' => 'i',
        'ó' => 'o',
        'ú' => 'u',
        'ñ' => 'n',
        'Á' => 'A',
        'É' => 'E',
        'Í' => 'I',
        'Ó' => 'O',
        'Ú' => 'U',
        'Ñ' => 'N',
        c => c,
    };
    const LOWER: [u16; 26] = [556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500];
    const UPPER: [u16; 26] = [667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611];
    let milli = match base {
        'a'..='z' => LOWER[base as usize - 'a' as usize],
        'A'..='Z' => UPPER[base as usize - 'A' as usize],
        '0'..='9' => 556,
        ' ' | '.' | ',' | ':' | ';' => 278,
        '(' | ')' | '-' => 333,
        _ => 556,
    };
    milli as f32 / 1000.0 * SIZE
}

fn loose_content(lines: &[String]) -> String {
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        let y = H - 60.0 - i as f32 * LEADING;
        let mut x = 50.0;
        for c in l.chars() {
            if c != ' ' {
                out.push_str(&format!("BT /F1 {SIZE} Tf {x:.2} {y} Td {} Tj ET\n", pdf_string(&c.to_string())));
            }
            x += advance(c);
        }
    }
    out
}

fn render_native(pdfium: &Pdfium, lines: &[String], dpi: u32) -> Result<Gray, String> {
    let pdf = build(&[PageContent::Text(native_content(lines, false), W, H)]);
    let doc = Doc::open(pdfium, &pdf).map_err(|f| f.detail)?;
    doc.render(0, dpi).map_err(|f| f.detail)
}

/// El 3% de los píxeles, al azar (con semilla), pasa a negro o a blanco.
fn noisy(mut g: Gray, seed: u64) -> Gray {
    let mut r = Lcg(seed ^ 0x5EED);
    for p in g.pixels.iter_mut() {
        if r.next() % 100 < 3 {
            *p = if r.next().is_multiple_of(2) { 0 } else { 255 };
        }
    }
    g
}

enum PageContent {
    /// Contenido, ancho y alto.
    Text(String, f32, f32),
    /// Imagen que cubre la página, ancho, alto y contenido opcional encima.
    Image(Gray, f32, f32, Option<String>),
}

fn compress(bytes: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(bytes).expect("en memoria");
    z.finish().expect("en memoria")
}

/// Un PDF con offsets de xref correctos y una fuente Helvetica compartida.
fn build(pages: &[PageContent]) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = Vec::new();
    // 1 catálogo, 2 páginas, 3 fuente; después, por página: página, contenido y quizás imagen.
    let mut kids = Vec::new();
    let mut body: Vec<Vec<u8>> = Vec::new();
    for p in pages {
        let base = 4 + body.len();
        kids.push(format!("{base} 0 R"));
        let (content, w, h, image) = match p {
            PageContent::Text(c, w, h) => (c.clone(), *w, *h, None),
            PageContent::Image(g, w, h, over) => (format!("q {w} 0 0 {h} 0 0 cm /Im0 Do Q\n{}", over.clone().unwrap_or_default()), *w, *h, Some(g)),
        };
        let xobject = if image.is_some() { format!(" /XObject << /Im0 {} 0 R >>", base + 2) } else { String::new() };
        body.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /Font << /F1 3 0 R >>{xobject} >> /Contents {} 0 R >>", base + 1).into_bytes());
        let data = compress(content.as_bytes());
        let mut s = format!("<< /Length {} /Filter /FlateDecode >>\nstream\n", data.len()).into_bytes();
        s.extend(&data);
        s.extend(b"\nendstream");
        body.push(s);
        if let Some(g) = image {
            let data = compress(&g.pixels);
            let mut s = format!("<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Length {} /Filter /FlateDecode >>\nstream\n", g.width, g.height, data.len()).into_bytes();
            s.extend(&data);
            s.extend(b"\nendstream");
            body.push(s);
        }
    }
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).into_bytes());
    objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec());
    objects.extend(body);
    let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

/// Distancia de edición entre dos textos, por carácter, con dos filas.
pub fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + usize::from(ca != cb));
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// El texto con los espacios colapsados: la comparación no castiga cortes de línea distintos.
pub fn squash(s: &str) -> Vec<char> {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect()
}

/// Tasa de error por carácter de `got` contra `truth`, en [0, ∞): 0 es perfecto.
pub fn cer(truth: &str, got: &str) -> f64 {
    let (t, g) = (squash(truth), squash(got));
    if t.is_empty() {
        return if g.is_empty() { 0.0 } else { 1.0 };
    }
    levenshtein(&t, &g) as f64 / t.len() as f64
}

/// Proporción de los importes de la verdad que aparecen, tal cual, en lo leído.
pub fn amount_recall(truth: &str, got: &str) -> (usize, usize) {
    let mut found: Vec<&str> = got.split_whitespace().filter(|w| crate::runner::is_amount(w)).collect();
    let expected: Vec<&str> = truth.split_whitespace().filter(|w| crate::runner::is_amount(w)).collect();
    let mut hits = 0;
    for e in &expected {
        if let Some(i) = found.iter().position(|f| f == e) {
            found.swap_remove(i);
            hits += 1;
        }
    }
    (hits, expected.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_page() {
        assert_eq!(balance_page(7), balance_page(7));
        assert_ne!(balance_page(7), balance_page(8));
        assert_eq!(balance_page(7).len(), 40);
    }

    #[test]
    fn errors_and_recall_are_measured_on_squashed_text() {
        assert_eq!(cer("Caja  y\nbancos", "Caja y bancos"), 0.0);
        assert!((cer("abcd", "abed") - 0.25).abs() < 1e-9);
        assert_eq!(amount_recall("Caja 1.234 (5.678) 9.999", "Caja 1.234 5.678 9.999"), (2, 3));
        assert_eq!(pdf_string("Situación (1)"), "(Situaci\\363n \\(1\\))");
    }
}

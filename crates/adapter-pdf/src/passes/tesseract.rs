//! OCR con Tesseract como proceso externo, para superficies sin capa de texto.
//!
//! Cada palabra reconocida entra a la IR como un `Glyph` cuyo texto es la palabra entera: es
//! la unidad mínima con posición conocida, y repartir la caja entre letras sería inventar.
//! Cada palabra lleva su confianza. Renderizar la superficie es cosa del adaptador que la
//! dibuja (un PDF con pdfium, una imagen tal cual): acá entra una imagen en grises y salen
//! palabras.
//!
//! Cambiar de motor es sumar otra implementación de `Pass`; la IR no cambia.

use ir::{BBox, Glyph, RenderMode};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Dónde está el motor y con qué modelo corre. Se descubre una vez y se comparte entre
/// workers.
#[derive(Debug, Clone)]
pub struct TesseractConfig {
    exe: PathBuf,
    tessdata: PathBuf,
    /// Dónde está `osd.traineddata`, si está: sin él no se detecta la orientación.
    osd: Option<PathBuf>,
    lang: String,
    dpi: u32,
    model: String,
}

impl TesseractConfig {
    /// Busca el ejecutable (`$TESSERACT`, el PATH o la instalación estándar de Windows) y el
    /// modelo del idioma (`$TESSDATA_PREFIX`, `vendor/tessdata` o la carpeta del ejecutable).
    pub fn discover(lang: &str) -> Result<Self, String> {
        let candidates: Vec<PathBuf> = std::env::var_os("TESSERACT")
            .map(PathBuf::from)
            .into_iter()
            .chain([PathBuf::from("tesseract"), PathBuf::from(r"C:\Program Files\Tesseract-OCR\tesseract.exe")])
            .collect();
        let (exe, version) = candidates
            .into_iter()
            .find_map(|exe| {
                let out = Command::new(&exe).arg("--version").output().ok()?;
                let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
                let v = text.lines().next()?.trim().strip_prefix("tesseract ")?.trim_start_matches('v').to_string();
                Some((exe, v))
            })
            .ok_or("no se encontró tesseract (definir $TESSERACT o instalarlo)")?;

        let vendored = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/tessdata");
        let beside_exe = exe.parent().map(|p| p.join("tessdata")).unwrap_or_default();
        let tessdata = std::env::var_os("TESSDATA_PREFIX")
            .map(PathBuf::from)
            .into_iter()
            .chain([vendored, beside_exe])
            .find(|d| d.join(format!("{lang}.traineddata")).exists())
            .ok_or_else(|| format!("no se encontró {lang}.traineddata (vendor/tessdata o $TESSDATA_PREFIX)"))?;

        // El modelo se identifica por el hash del archivo: dos "spa" distintos no se confunden.
        let model_bytes = std::fs::read(tessdata.join(format!("{lang}.traineddata"))).map_err(|e| e.to_string())?;
        let digest: String = Sha256::digest(&model_bytes).iter().take(6).map(|b| format!("{b:02x}")).collect();
        let dpi = 300;
        let osd = [tessdata.clone(), exe.parent().map(|p| p.join("tessdata")).unwrap_or_default()].into_iter().find(|d| d.join("osd.traineddata").exists());
        let model = format!("tesseract {version} {lang}.traineddata@{digest} {dpi}dpi gris{}", if osd.is_some() { " +osd-guarda+salteo" } else { "" });
        Ok(TesseractConfig { exe, tessdata, osd, lang: lang.into(), dpi, model })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Resolución a la que hay que renderizar la superficie.
    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// Cuántos cuartos de vuelta en sentido horario hay que girar la imagen para que el texto
    /// quede derecho, según el OSD de Tesseract, si responde con confianza. `None` sin
    /// `osd.traineddata`, en una hoja sin texto suficiente o si duda.
    pub fn orientation(&self, image: &[u8]) -> Option<u32> {
        let osd = self.osd.as_ref()?;
        let mut child = Command::new(&self.exe)
            .args(["stdin", "stdout", "--psm", "0", "--dpi", &self.dpi.to_string(), "--tessdata-dir"])
            .arg(osd)
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let data = image.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&data));
        let out = child.wait_with_output().ok()?;
        let _ = writer.join();
        let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.trim().parse::<f32>().ok());
        let (rotate, conf) = (get("Rotate:")?, get("Orientation confidence:")?);
        (conf >= OSD_MIN_CONFIDENCE).then_some((rotate as u32 / 90) % 4)
    }

    /// Como [`read`](Self::read), pero si el OSD dice que el texto está girado, lee la imagen
    /// derecha y devuelve las palabras en las coordenadas de la hoja con su ángulo (90, 180 o
    /// 270), como cualquier texto girado del PDF.
    ///
    /// El OSD no alcanza solo: a veces gira una hoja derecha (una portada con logo) y confunde
    /// cabeza abajo con 90°. Por eso, cuando pide girar, también se lee la hoja sin girar y,
    /// si pidió un cuarto de vuelta, cabeza abajo; gana la lectura con más caracteres leídos
    /// con confianza (ver `docs/experimentos/osd-guarda.md`).
    ///
    /// La lectura sin girar se hace primero, porque siempre hace falta, y si ya sale creíble
    /// el OSD no se consulta: una hoja girada leída derecha da basura de confianza baja (ver
    /// `docs/experimentos/osd-salteo.md`).
    pub fn read_oriented(&self, image: Vec<u8>) -> Result<Vec<Glyph>, String> {
        let upright = self.read(image.clone())?;
        if credible(&upright) {
            return Ok(upright);
        }
        let q = match self.orientation(&image) {
            None | Some(0) => return Ok(upright),
            Some(q) => q,
        };
        let (w, h) = pgm_size(&image).ok_or("PGM sin encabezado")?;
        let k = 72.0 / self.dpi as f32;
        let mut best = (confident_chars(&upright), 0, upright);
        let mut candidates = vec![q];
        if q % 2 == 1 {
            candidates.push(2);
        }
        for c in candidates {
            let words = self.read(rotate_pgm(&image, c))?;
            let score = confident_chars(&words);
            if score > best.0 {
                best = (score, c, words);
            }
        }
        let (_, c, words) = best;
        Ok(words.into_iter().map(|g| unrotate_word(g, c, w as f32 * k, h as f32 * k)).collect())
    }

    /// Las palabras de una imagen PGM (P5) en grises renderizada a `dpi()`, con sus cajas en
    /// puntos.
    pub fn read(&self, image: Vec<u8>) -> Result<Vec<Glyph>, String> {
        Ok(words_from_tsv(&self.recognize(image)?, self.dpi))
    }

    fn recognize(&self, image: Vec<u8>) -> Result<String, String> {
        let c = self;
        let mut child = Command::new(&c.exe)
            .args(["stdin", "stdout", "-l", &c.lang, "--psm", "3", "--dpi", &c.dpi.to_string(), "--tessdata-dir"])
            .arg(&c.tessdata)
            // Parámetros directos y no el config `tsv`: ese archivo vive en tessdata/configs y
            // con un --tessdata-dir propio no se encuentra (Tesseract cae a texto sin avisar).
            .args(["-c", "tessedit_create_tsv=1", "-c", "tessedit_create_txt=0"])
            // Un hilo: resultados reproducibles y sin pelear por CPU si se paraleliza afuera.
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || stdin.write_all(&image));
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        writer.join().map_err(|_| "falló la escritura a tesseract".to_string())?.map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let tsv = String::from_utf8_lossy(&out.stdout).into_owned();
        if !tsv.starts_with("level\t") {
            return Err(format!("tesseract no devolvió TSV: {:?}", tsv.chars().take(60).collect::<String>()));
        }
        Ok(tsv)
    }
}

/// Por debajo de esta confianza de orientación, el OSD adivina: en la muestra, las hojas
/// derechas dan valores bajos y las giradas, altos (ver `docs/experimentos/ocr-orientacion.md`).
const OSD_MIN_CONFIDENCE: f32 = 2.0;

fn pgm_size(pgm: &[u8]) -> Option<(usize, usize)> {
    let head = String::from_utf8_lossy(&pgm[..32.min(pgm.len())]).into_owned();
    let mut it = head.split_ascii_whitespace();
    (it.next()? == "P5").then_some(())?;
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

/// La imagen PGM girada `q` cuartos de vuelta en sentido horario.
pub fn rotate_pgm(pgm: &[u8], q: u32) -> Vec<u8> {
    let Some((w, h)) = pgm_size(pgm) else { return pgm.to_vec() };
    let px = &pgm[format!("P5
{w} {h}
255
").len()..];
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
            out[ny * nw + nx] = px[y * w + x];
        }
    }
    let mut v = format!("P5
{nw} {nh}
255
").into_bytes();
    v.extend(out);
    v
}

/// Una palabra leída en la imagen girada `q` cuartos (horario), llevada a la hoja de `w × h`
/// puntos. El texto que hubo que girar 90° para leer sube por la hoja: ángulo 270.
fn unrotate_word(mut g: Glyph, q: u32, w: f32, h: f32) -> Glyph {
    let back = |(x, y): (f32, f32)| match q % 4 {
        1 => (y, h - x),
        2 => (w - x, h - y),
        3 => (w - y, x),
        _ => (x, y),
    };
    let b = g.bbox;
    let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)].map(back);
    let r2 = |v: f32| (v * 100.0).round() / 100.0;
    let (xs, ys) = (corners.map(|p| p.0), corners.map(|p| p.1));
    g.bbox = BBox { x0: r2(xs.iter().copied().fold(f32::MAX, f32::min)), y0: r2(ys.iter().copied().fold(f32::MAX, f32::min)), x1: r2(xs.iter().copied().fold(f32::MIN, f32::max)), y1: r2(ys.iter().copied().fold(f32::MIN, f32::max)) };
    let o = back(g.origin);
    g.origin = (r2(o.0), r2(o.1));
    g.angle = match q % 4 {
        1 => 270.0,
        2 => 180.0,
        3 => 90.0,
        _ => 0.0,
    };
    g
}

/// Cuánto texto creíble tiene una lectura: los caracteres alfanuméricos de las palabras con
/// confianza de 0,85 o más. Una hoja leída girada da basura con confianza baja, y una leída
/// derecha, la mayoría de sus palabras por encima (ver `docs/experimentos/ocr-vs-nativo.md`).
/// Una lectura que no hace falta orientar: bastante texto y casi todo leído con confianza.
fn credible(words: &[Glyph]) -> bool {
    let all: f32 = words.iter().map(|g| g.text.chars().filter(|c| c.is_alphanumeric()).count() as f32).sum();
    let sure = confident_chars(words);
    sure >= CREDIBLE_CHARS && sure >= CREDIBLE_SHARE * all
}

/// Umbrales de [`credible`]: caracteres confiables mínimos y su proporción sobre el total.
const CREDIBLE_CHARS: f32 = 200.0;
const CREDIBLE_SHARE: f32 = 0.8;

fn confident_chars(words: &[Glyph]) -> f32 {
    words.iter().filter(|g| g.confidence.unwrap_or(0.0) >= 0.85).map(|g| g.text.chars().filter(|c| c.is_alphanumeric()).count() as f32).sum()
}

/// Palabras del TSV de Tesseract (nivel 5), con la caja pasada de píxeles a puntos.
pub fn words_from_tsv(tsv: &str, dpi: u32) -> Vec<Glyph> {
    let k = 72.0 / dpi as f32;
    let r2 = |v: f32| (v * 100.0).round() / 100.0;
    tsv.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 12 || f[0] != "5" {
                return None;
            }
            let text = f[11].trim();
            let conf: f32 = f[10].parse().ok()?;
            if text.is_empty() || conf < 0.0 {
                return None;
            }
            let n = |i: usize| f[i].parse::<f32>().ok().map(|v| v * k);
            let (left, top, width, height) = (n(6)?, n(7)?, n(8)?, n(9)?);
            let bbox = BBox { x0: r2(left), y0: r2(top), x1: r2(left + width), y1: r2(top + height) };
            Some(Glyph {
                text: text.to_string(),
                bbox,
                origin: (bbox.x0, bbox.y1),
                size: r2(height),
                font: "ocr".into(),
                weight: None,
                italic: false,
                angle: 0.0,
                render_mode: RenderMode::Fill,
                color: None,
                object: None,
                confidence: Some((conf / 100.0 * 1000.0).round() / 1000.0),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext
1\t1\t0\t0\t0\t0\t0\t0\t2480\t3508\t-1\t
4\t1\t1\t1\t1\t0\t300\t600\t900\t50\t-1\t
5\t1\t1\t1\t1\t1\t300\t600\t250\t50\t96.5\tACTIVO
5\t1\t1\t1\t1\t2\t1200\t600\t300\t50\t71.25\t57.743.319
5\t1\t1\t1\t1\t3\t1600\t600\t10\t50\t95\t
";

    #[test]
    fn a_word_read_upright_goes_back_to_the_page_with_its_angle() {
        // Una hoja de 100 × 200 pt con el texto subiendo: girada 90° horario queda de 200 × 100.
        let w = words_from_tsv(TSV, 300).remove(0);
        let g = unrotate_word(w.clone(), 1, 100.0, 200.0);
        assert_eq!(g.angle, 270.0);
        // Lo que estaba arriba a la izquierda en la imagen derecha queda abajo a la izquierda.
        assert_eq!((g.bbox.x0, g.bbox.y0, g.bbox.x1, g.bbox.y1), (144.0, 68.0, 156.0, 128.0));
        assert_eq!(unrotate_word(w.clone(), 0, 100.0, 200.0).bbox, w.bbox);
        // Ida y vuelta de la imagen.
        let pgm = [b"P5
3 2
255
".as_slice(), &[1, 2, 3, 4, 5, 6]].concat();
        assert_eq!(rotate_pgm(&rotate_pgm(&pgm, 1), 3), pgm);
        assert_eq!(&rotate_pgm(&pgm, 1)[11..], &[4, 1, 5, 2, 6, 3]);
    }

    #[test]
    fn only_confident_alphanumerics_count_as_credible_text() {
        let w = words_from_tsv(TSV, 300);
        // ACTIVO (0,965) cuenta sus 6 letras; el importe (0,71) no cuenta.
        assert_eq!(confident_chars(&w), 6.0);
    }

    #[test]
    fn a_short_or_doubtful_reading_still_asks_the_osd() {
        let w = words_from_tsv(TSV, 300);
        assert!(!credible(&w), "6 caracteres confiables no alcanzan");
        let many: Vec<Glyph> = (0..40).flat_map(|_| w[..1].to_vec()).collect();
        assert!(credible(&many), "240 confiables y todos seguros");
        let mixed: Vec<Glyph> = many.iter().cloned().chain((0..30).map(|_| w[1].clone())).collect();
        assert!(!credible(&mixed), "demasiado texto dudoso");
    }

    #[test]
    fn tsv_words_become_glyphs_in_points_with_confidence() {
        let w = words_from_tsv(TSV, 300);
        assert_eq!(w.len(), 2, "solo nivel 5 con texto");
        assert_eq!(w[0].text, "ACTIVO");
        // 300 px a 300 dpi = 1 pulgada = 72 pt.
        assert_eq!((w[0].bbox.x0, w[0].bbox.y0, w[0].bbox.x1, w[0].bbox.y1), (72.0, 144.0, 132.0, 156.0));
        assert_eq!(w[0].confidence, Some(0.965));
        assert_eq!(w[1].confidence, Some(0.713));
        assert_eq!(w[1].origin, (w[1].bbox.x0, w[1].bbox.y1));
    }
}

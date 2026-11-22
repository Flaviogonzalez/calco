//! OCR con Tesseract como proceso externo. Entra una imagen en grises ([`Gray`]) y salen
//! palabras: no le importa de qué formato salió la imagen.
//!
//! Cada palabra reconocida es un [`Glyph`] cuyo texto es la palabra entera: es la unidad mínima
//! con posición conocida, y repartir la caja entre letras sería inventar. Lleva
//! [`Source::Ocr`] y la confianza del modelo.
//!
//! Lo que es de Tesseract queda acá: cómo encontrar la orientación de una hoja girada sin
//! creerle ciegamente al OSD, y qué artefactos inventa al leer (las `|` de los bordes de tabla,
//! las letras que lee en una corrida de puntos guía). Qué páginas leer y si sumar o reemplazar
//! el texto nativo es decisión de la política.

use crate::image::Gray;
use crate::ir::{BBox, BLACK, Geometry, Glyph, RenderMode, Source, Step};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Cuándo pasar el filtro de mediana antes de leer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denoise {
    Off,
    Always,
    /// Solo si la imagen tiene más motas que [`SPECKLE`].
    Auto,
}

/// Motas por píxel ([`Gray::speckle`]) a partir de las cuales [`Denoise::Auto`] filtra. Las
/// primeras páginas escaneadas del conjunto fijo del corpus CNV dan como mucho 1e-5, y un
/// escaneo a 100 dpi con 3 % de sal y pimienta da 1,3e-3: el umbral queda a un factor de 50 de
/// cada lado.
pub const SPECKLE: f64 = 0.0005;

/// Dónde está el motor y con qué modelo corre. Se descubre una vez y se comparte entre hilos.
#[derive(Debug, Clone)]
pub struct Tesseract {
    exe: PathBuf,
    tessdata: PathBuf,
    /// Dónde está `osd.traineddata`, si está: sin él no se detecta la orientación.
    osd: Option<PathBuf>,
    lang: String,
    dpi: u32,
    /// Filtro de mediana 3×3 antes de leer (ver [`Tesseract::with_denoise`]).
    denoise: Denoise,
    version: String,
    digest: String,
    model: String,
}

/// Lo que leyó [`Tesseract::read_oriented`].
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub words: Vec<Glyph>,
    /// Cuartos de vuelta en sentido horario que hubo que girar la imagen para leerla (0 si se
    /// leyó derecha).
    pub turned: u32,
    /// Caracteres alfanuméricos leídos con confianza alta: la medida con la que se eligió la
    /// orientación.
    pub confident_chars: f32,
    /// Cuántas veces se llamó a Tesseract, contando el OSD: lo que costó la página.
    pub calls: u32,
}

impl Reading {
    pub fn step(&self, ocr: &Tesseract) -> Step {
        let measures = BTreeMap::from([("words".into(), self.words.len() as f64), ("turned".into(), self.turned as f64), ("confident_chars".into(), self.confident_chars as f64), ("calls".into(), self.calls as f64)]);
        Step::new(ocr.model()).measures(measures).note(match self.turned {
            0 => "leída derecha".to_string(),
            q => format!("leída girada {}°", q * 90),
        })
    }
}

/// Cómo entra lo leído a la geometría.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Se suma al texto nativo (una hoja escaneada, una portada en curvas).
    Add,
    /// Reemplaza el texto nativo, que se sabe malo (fuentes sin Unicode útil).
    Replace,
}

impl Tesseract {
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
        let vendored = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/tessdata");
        let beside_exe = exe.parent().map(|p| p.join("tessdata")).unwrap_or_default();
        let tessdata = std::env::var_os("TESSDATA_PREFIX")
            .map(PathBuf::from)
            .into_iter()
            .chain([vendored, beside_exe.clone()])
            .find(|d| d.join(format!("{lang}.traineddata")).exists())
            .ok_or_else(|| format!("no se encontró {lang}.traineddata (vendor/tessdata o $TESSDATA_PREFIX)"))?;
        // El modelo se identifica por el hash del archivo: dos "spa" distintos no se confunden.
        let model_bytes = std::fs::read(tessdata.join(format!("{lang}.traineddata"))).map_err(|e| e.to_string())?;
        let digest: String = Sha256::digest(&model_bytes).iter().take(6).map(|b| format!("{b:02x}")).collect();
        let dpi = 300;
        let osd = [tessdata.clone(), beside_exe].into_iter().find(|d| d.join("osd.traineddata").exists());
        let mut t = Tesseract { exe, tessdata, osd, lang: lang.into(), dpi, denoise: Denoise::Off, version, digest, model: String::new() };
        t.describe();
        Ok(t)
    }

    /// Otra resolución de render (300 por defecto). Menos dpi es más rápido; el benchmark dice
    /// cuánto se pierde.
    pub fn with_dpi(mut self, dpi: u32) -> Self {
        self.dpi = dpi.clamp(72, 600);
        self.describe();
        self
    }

    /// Filtro de mediana 3×3 sobre la imagen antes de leerla: limpia el ruido de sal y pimienta
    /// de un escaneo malo, a costa de afinar trazos muy finos. Con [`Denoise::Auto`] se filtra
    /// solo la imagen que tiene puntos sueltos ([`Gray::speckle`]).
    pub fn with_denoise(mut self, mode: Denoise) -> Self {
        self.denoise = mode;
        self.describe();
        self
    }

    fn describe(&mut self) {
        let (version, lang, digest, dpi) = (&self.version, &self.lang, &self.digest, self.dpi);
        self.model = format!("tesseract {version} {lang}.traineddata@{digest} {dpi}dpi gris{}{}", match self.denoise {
            Denoise::Off => "",
            Denoise::Always => " +mediana",
            Denoise::Auto => " +mediana-si-hay-motas",
        }, if self.osd.is_some() { " +osd-guarda+salteo" } else { "" });
    }

    /// Motor, modelo con su hash y configuración: lo que va a la traza.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Resolución a la que hay que renderizar la superficie.
    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// Las palabras de la imagen leída tal cual, con sus cajas en puntos y sin los artefactos
    /// conocidos de Tesseract.
    pub fn read(&self, image: &Gray) -> Result<Vec<Glyph>, String> {
        let filter = match self.denoise {
            Denoise::Off => false,
            Denoise::Always => true,
            Denoise::Auto => image.speckle() > SPECKLE,
        };
        let tsv = if filter { self.recognize(&image.median3())? } else { self.recognize(image)? };
        Ok(clean(words_from_tsv(&tsv, self.dpi)))
    }

    /// Como [`read`](Self::read), pero si la hoja está girada la lee derecha y devuelve las
    /// palabras en las coordenadas de la hoja con su ángulo (90, 180 o 270), como cualquier texto
    /// girado del PDF.
    ///
    /// La lectura sin girar va primero, porque siempre hace falta, y si ya sale creíble el OSD no
    /// se consulta: una hoja girada leída derecha da basura de confianza baja (ver
    /// `docs/experimentos/osd-salteo.md`). El OSD solo no alcanza: a veces gira una hoja derecha
    /// (una portada con logo) y confunde cabeza abajo con 90°. Por eso, cuando pide girar, también
    /// se lee cabeza abajo si pidió un cuarto de vuelta, y gana la lectura con más caracteres
    /// leídos con confianza (ver `docs/experimentos/osd-guarda.md`).
    pub fn read_oriented(&self, image: &Gray) -> Result<Reading, String> {
        let upright = self.read(image)?;
        let upright_score = confident_chars(&upright);
        let mut calls = 1;
        // Tesseract lee solo los renglones verticales de una hoja girada, pero devuelve las
        // palabras como columnas sin ángulo: parece creíble y no lo es. Si la mayoría de las
        // palabras son verticales, la lectura derecha se ignora y se lee la hoja girada un cuarto
        // (ver `docs/experimentos/ocr-vertical.md`).
        let vertical = mostly_vertical(&upright);
        if credible(&upright) && !vertical {
            return Ok(Reading { words: upright, turned: 0, confident_chars: upright_score, calls });
        }
        let candidates = if vertical {
            // La lectura derecha dice para qué lado corre el texto, así que en general alcanza
            // con un cuarto de vuelta; si no está claro, se prueban los dos.
            match flow(&upright) {
                Some(q) => vec![q, 4 - q],
                None => vec![1, 3],
            }
        } else {
            calls += 1;
            match self.orientation(image) {
                None | Some(0) => return Ok(Reading { words: upright, turned: 0, confident_chars: upright_score, calls }),
                // Cuando pide un cuarto de vuelta, también se prueba cabeza abajo.
                Some(q) if q % 2 == 1 => vec![q, 2],
                Some(q) => vec![q],
            }
        };
        let k = 72.0 / self.dpi as f32;
        let (w, h) = (image.width as f32 * k, image.height as f32 * k);
        let mut best = if vertical { (f32::MIN, 0, upright) } else { (upright_score, 0, upright) };
        for (i, c) in candidates.into_iter().enumerate() {
            // Con la dirección deducida, la segunda lectura solo hace falta si la primera no es
            // creíble.
            if vertical && i > 0 && best.1 != 0 && credible(&best.2) {
                break;
            }
            let words = self.read(&image.rotate(c))?;
            calls += 1;
            let score = confident_chars(&words);
            if score > best.0 {
                best = (score, c, words);
            }
        }
        let (score, c, words) = best;
        Ok(Reading { words: words.into_iter().map(|g| unrotate_word(g, c, w, h)).collect(), turned: c, confident_chars: score, calls })
    }

    /// Cuántos cuartos de vuelta en sentido horario hay que girar la imagen para que el texto
    /// quede derecho, según el OSD, si responde con confianza. `None` sin `osd.traineddata`, en
    /// una hoja sin texto suficiente o si duda.
    pub fn orientation(&self, image: &Gray) -> Option<u32> {
        let osd = self.osd.as_ref()?;
        let out = self.run(&["--psm", "0"], osd, image).ok()?;
        let get = |k: &str| out.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.trim().parse::<f32>().ok());
        let (rotate, conf) = (get("Rotate:")?, get("Orientation confidence:")?);
        (conf >= OSD_MIN_CONFIDENCE).then_some((rotate as u32 / 90) % 4)
    }

    fn recognize(&self, image: &Gray) -> Result<String, String> {
        // Parámetros directos y no el config `tsv`: ese archivo vive en tessdata/configs y con
        // un --tessdata-dir propio no se encuentra (Tesseract cae a texto sin avisar).
        let tsv = self.run(&["-l", &self.lang, "--psm", "3", "-c", "tessedit_create_tsv=1", "-c", "tessedit_create_txt=0"], &self.tessdata, image)?;
        if !tsv.starts_with("level") {
            return Err(format!("tesseract no devolvió TSV: {:?}", tsv.chars().take(60).collect::<String>()));
        }
        Ok(tsv)
    }

    /// Corre Tesseract sobre la imagen por stdin y devuelve stdout (más stderr, donde el OSD
    /// escribe).
    fn run(&self, args: &[&str], tessdata: &Path, image: &Gray) -> Result<String, String> {
        let mut child = Command::new(&self.exe)
            .args(["stdin", "stdout", "--dpi", &self.dpi.to_string()])
            .args(args)
            .arg("--tessdata-dir")
            .arg(tessdata)
            // Un hilo: resultados reproducibles y sin pelear por CPU si se paraleliza afuera.
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut stdin = child.stdin.take().ok_or("sin stdin")?;
        let data = image.to_pgm();
        let writer = std::thread::spawn(move || stdin.write_all(&data));
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        writer.join().map_err(|_| "falló la escritura a tesseract".to_string())?.map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok(stdout + &String::from_utf8_lossy(&out.stderr))
    }
}

/// Suma o reemplaza el texto de la geometría con lo leído. Si el texto estaba convertido en
/// curvas, los tramos rectos de las letras quedaron como trazos: los que caen dentro de una
/// palabra reconocida son parte de ella y se quitan.
pub fn apply(g: &mut Geometry, words: Vec<Glyph>, mode: Mode) {
    g.strokes.retain(|s| !words.iter().any(|w| inside(&s.bbox, &w.bbox)));
    if mode == Mode::Replace {
        g.glyphs.clear();
    }
    g.glyphs.extend(words);
}

/// La caja `a` cae dentro de `b`, con medio punto de holgura.
fn inside(a: &BBox, b: &BBox) -> bool {
    a.x0 >= b.x0 - 0.5 && a.x1 <= b.x1 + 0.5 && a.y0 >= b.y0 - 0.5 && a.y1 <= b.y1 + 0.5
}

/// Por debajo de esta confianza de orientación, el OSD adivina: las hojas derechas dan valores
/// bajos y las giradas, altos (ver `docs/experimentos/ocr-orientacion.md`).
const OSD_MIN_CONFIDENCE: f32 = 2.0;

/// Una lectura que no hace falta orientar: bastante texto y casi todo leído con confianza.
const CREDIBLE_CHARS: f32 = 200.0;
const CREDIBLE_SHARE: f32 = 0.8;
/// Confianza a partir de la cual un carácter cuenta como leído con seguridad (ver
/// `docs/experimentos/ocr-vs-nativo.md`).
const SURE: f32 = 0.85;

fn credible(words: &[Glyph]) -> bool {
    let all: f32 = words.iter().map(|g| g.text.chars().filter(|c| c.is_alphanumeric()).count() as f32).sum();
    let sure = confident_chars(words);
    sure >= CREDIBLE_CHARS && sure >= CREDIBLE_SHARE * all
}

/// La mayoría de las palabras de tres caracteres o más son más altas que anchas: los renglones
/// van de arriba abajo o de abajo arriba.
fn mostly_vertical(words: &[Glyph]) -> bool {
    let long: Vec<&Glyph> = words.iter().filter(|g| g.text.chars().count() >= 3).collect();
    long.len() >= 5 && long.iter().filter(|g| g.bbox.height() > g.bbox.width()).count() * 2 > long.len()
}

/// Para qué lado corre el texto de una hoja girada, según la lectura derecha. Tesseract lee las
/// columnas siempre de arriba abajo: si el texto baja, las palabras le salen bien; si sube, las lee
/// cabeza abajo y salen basura. En el conjunto sintético, las palabras verticales seguras son el
/// 100 % en un caso y el 9 % en el otro. Si baja, la imagen se endereza con tres cuartos de vuelta;
/// si sube, con uno. `None` con menos de cinco palabras verticales o una proporción ambigua.
fn flow(words: &[Glyph]) -> Option<u32> {
    let tall: Vec<&Glyph> = words.iter().filter(|g| g.text.chars().count() >= 2 && g.bbox.height() > g.bbox.width()).collect();
    if tall.len() < 5 {
        return None;
    }
    let sure = tall.iter().filter(|g| g.confidence >= SURE).count() as f32 / tall.len() as f32;
    if sure >= 0.6 {
        Some(3)
    } else if sure <= 0.3 {
        Some(1)
    } else {
        None
    }
}

fn confident_chars(words: &[Glyph]) -> f32 {
    words.iter().filter(|g| g.confidence >= SURE).map(|g| g.text.chars().filter(|c| c.is_alphanumeric()).count() as f32).sum()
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

fn r2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// Palabras del TSV de Tesseract (nivel 5), con la caja pasada de píxeles a puntos.
pub fn words_from_tsv(tsv: &str, dpi: u32) -> Vec<Glyph> {
    let k = 72.0 / dpi as f32;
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
                bold: false,
                italic: false,
                angle: 0.0,
                render_mode: RenderMode::Fill,
                color: BLACK,
                source: Source::Ocr,
                confidence: (conf / 100.0 * 1000.0).round() / 1000.0,
            })
        })
        .collect()
}

/// Letras que Tesseract inventa al leer una corrida de puntos guía (`......eeemene`).
const LEADER_NOISE: &str = ".,:;-_eéecmnrvwuiolstad1'´`";

/// Los artefactos conocidos de Tesseract, fuera:
///
/// - Los bordes verticales de una tabla leídos como `|`: son trazos, no texto.
/// - Los puntos guía leídos como letras: desde la primera corrida de 4 o más puntos, si lo que
///   sigue es solo relleno, se corta. Queda el rótulo (`EFECTIVO......eeemene` → `EFECTIVO`,
///   con la caja recortada en proporción) o nada, si la palabra era toda guía.
pub fn clean(words: Vec<Glyph>) -> Vec<Glyph> {
    words.into_iter().filter(|g| !g.text.chars().all(|c| c == '|')).filter_map(leader_dots).collect()
}

fn leader_dots(mut g: Glyph) -> Option<Glyph> {
    let Some(at) = g.text.find("....") else { return Some(g) };
    let tail = &g.text[at..];
    if !tail.chars().all(|c| LEADER_NOISE.contains(c)) {
        return Some(g);
    }
    let head = g.text[..at].trim_end_matches(['.', ' ']).to_string();
    if head.chars().count() < 2 {
        return None;
    }
    let share = head.chars().count() as f32 / g.text.chars().count() as f32;
    g.bbox.x1 = g.bbox.x0 + g.bbox.width() * share;
    g.text = head;
    Some(g)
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
    }

    #[test]
    fn only_confident_alphanumerics_count_as_credible_text() {
        let w = words_from_tsv(TSV, 300);
        // ACTIVO (0,965) cuenta sus 6 letras; el importe (0,71) no cuenta.
        assert_eq!(confident_chars(&w), 6.0);
        assert!(!credible(&w), "6 caracteres confiables no alcanzan");
        let many: Vec<Glyph> = (0..40).flat_map(|_| w[..1].to_vec()).collect();
        assert!(credible(&many), "240 confiables y todos seguros");
        let mixed: Vec<Glyph> = many.iter().cloned().chain((0..30).map(|_| w[1].clone())).collect();
        assert!(!credible(&mixed), "demasiado texto dudoso");
    }

    #[test]
    fn vertical_words_mean_a_turned_page() {
        let w = words_from_tsv(TSV, 300).remove(0);
        let turned = |g: &Glyph| Glyph { bbox: BBox { x0: g.bbox.x0, y0: g.bbox.y0, x1: g.bbox.x0 + 10.0, y1: g.bbox.y0 + 60.0 }, ..g.clone() };
        assert!(!mostly_vertical(&vec![w.clone(); 6]));
        assert!(mostly_vertical(&vec![turned(&w); 6]));
        assert!(!mostly_vertical(&vec![turned(&w); 3]), "pocas palabras no alcanzan");
    }

    #[test]
    fn the_confidence_of_vertical_words_says_which_way_the_text_runs() {
        let w = words_from_tsv(TSV, 300).remove(0);
        let tall = |conf: f32| Glyph { bbox: BBox { x0: 100.0, y0: 0.0, x1: 110.0, y1: 60.0 }, confidence: conf, ..w.clone() };
        assert_eq!(flow(&vec![tall(0.95); 8]), Some(3), "legibles: el texto baja");
        assert_eq!(flow(&vec![tall(0.30); 8]), Some(1), "basura: Tesseract las leyó cabeza abajo, el texto sube");
        let half: Vec<Glyph> = (0..8).map(|i| tall(if i % 2 == 0 { 0.95 } else { 0.3 })).collect();
        assert_eq!(flow(&half), None, "ambiguo: se prueban los dos lados");
        assert_eq!(flow(&vec![tall(0.95); 3]), None, "pocas palabras no alcanzan");
    }

    #[test]
    fn tsv_words_become_glyphs_in_points_with_confidence() {
        let w = words_from_tsv(TSV, 300);
        assert_eq!(w.len(), 2, "solo nivel 5 con texto");
        assert_eq!(w[0].text, "ACTIVO");
        // 300 px a 300 dpi = 1 pulgada = 72 pt.
        assert_eq!((w[0].bbox.x0, w[0].bbox.y0, w[0].bbox.x1, w[0].bbox.y1), (72.0, 144.0, 132.0, 156.0));
        assert_eq!((w[0].confidence, w[1].confidence), (0.965, 0.713));
        assert_eq!(w[0].source, Source::Ocr);
        assert_eq!(w[1].origin, (w[1].bbox.x0, w[1].bbox.y1));
    }

    fn word(text: &str) -> Glyph {
        Glyph { text: text.into(), bbox: BBox { x0: 0.0, y0: 0.0, x1: 100.0, y1: 10.0 }, ..words_from_tsv(TSV, 300).remove(0) }
    }

    #[test]
    fn table_rules_and_leader_dots_are_cleaned() {
        let out = clean(vec![word("|"), word("||"), word("EFECTIVO..................e.eeeeemeene"), word("..............eercereereereevecvecerene"), word("Total....1.234.567")]);
        let texts: Vec<&str> = out.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(texts, ["EFECTIVO", "Total....1.234.567"]);
        assert!(out[0].bbox.x1 < 30.0, "la caja se recorta: {:?}", out[0].bbox);
    }

    #[test]
    fn replacing_drops_native_text_and_strokes_inside_words() {
        let mut g = Geometry::new(200.0, 200.0);
        g.glyphs.push(Glyph { source: Source::Native, ..word("basura") });
        g.strokes.push(crate::ir::Stroke { bbox: BBox { x0: 10.0, y0: 2.0, x1: 10.6, y1: 9.0 }, horizontal: false, filled: true, color: BLACK });
        g.strokes.push(crate::ir::Stroke { bbox: BBox { x0: 150.0, y0: 2.0, x1: 190.0, y1: 3.0 }, horizontal: true, filled: true, color: BLACK });
        apply(&mut g, vec![word("ACTIVO")], Mode::Replace);
        assert_eq!(g.glyphs.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["ACTIVO"]);
        assert_eq!(g.strokes.len(), 1, "el trazo dentro de la palabra era parte de una letra");
    }
}

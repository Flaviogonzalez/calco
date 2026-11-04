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
        let model = format!("tesseract {version} {lang}.traineddata@{digest} {dpi}dpi gris");
        Ok(TesseractConfig { exe, tessdata, lang: lang.into(), dpi, model })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Resolución a la que hay que renderizar la superficie.
    pub fn dpi(&self) -> u32 {
        self.dpi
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

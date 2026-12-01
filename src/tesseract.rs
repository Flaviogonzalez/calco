use crate::Error;
use crate::image::Gray;
use crate::ir::{BBox, BLACK, Geometry, Glyph, RenderMode, Source, Step};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Whether to median-filter images before OCR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denoise {
    /// Never.
    Off,
    /// Always.
    Always,
    /// Only when the image is speckled.
    Auto,
}

/// Speckle fraction above which [`Denoise::Auto`] filters.
pub const SPECKLE: f64 = 0.0005;

/// A discovered Tesseract executable and model.
#[derive(Debug, Clone)]
pub struct Tesseract {
    exe: PathBuf,
    tessdata: PathBuf,
    osd: Option<PathBuf>,
    lang: String,
    dpi: u32,
    denoise: Denoise,
    version: String,
    digest: String,
    model: String,
}

/// The result of reading an image in its best orientation.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// Words in surface coordinates.
    pub words: Vec<Glyph>,
    /// Quarter turns clockwise that gave the best reading.
    pub turned: u32,
    /// Characters read with high confidence: the orientation score.
    pub confident_chars: f32,
    /// Tesseract invocations used.
    pub calls: u32,
}

impl Reading {
    /// The trace step describing the reading.
    pub fn step(&self, ocr: &Tesseract) -> Step {
        let measures = BTreeMap::from([
            ("words".into(), self.words.len() as f64),
            ("turned".into(), self.turned as f64),
            ("confident_chars".into(), self.confident_chars as f64),
            ("calls".into(), self.calls as f64),
        ]);
        Step::new(ocr.model()).measures(measures).note(match self.turned {
            0 => "read upright".to_string(),
            q => format!("read rotated {}°", q * 90),
        })
    }
}

/// How OCR words combine with the native glyphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Keep native glyphs and add the words.
    Add,
    /// Drop native glyphs and use only the words.
    Replace,
}

impl Tesseract {
    /// Finds Tesseract and the model for `lang` (`$TESSERACT`, `$TESSDATA_PREFIX`, `vendor/tessdata`).
    pub fn discover(lang: &str) -> Result<Self, Error> {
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
            .ok_or_else(|| Error::NotFound("tesseract (set $TESSERACT or install it)".into()))?;
        let vendored = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/tessdata");
        let beside_exe = exe.parent().map(|p| p.join("tessdata")).unwrap_or_default();
        let tessdata = std::env::var_os("TESSDATA_PREFIX")
            .map(PathBuf::from)
            .into_iter()
            .chain([vendored, beside_exe.clone()])
            .find(|d| d.join(format!("{lang}.traineddata")).exists())
            .ok_or_else(|| Error::NotFound(format!("{lang}.traineddata (vendor/tessdata or $TESSDATA_PREFIX)")))?;
        let model_path = tessdata.join(format!("{lang}.traineddata"));
        let model_bytes = std::fs::read(&model_path).map_err(|e| Error::io(&model_path, e))?;
        let digest: String = Sha256::digest(&model_bytes).iter().take(6).map(|b| format!("{b:02x}")).collect();
        let dpi = 300;
        let osd = [tessdata.clone(), beside_exe].into_iter().find(|d| d.join("osd.traineddata").exists());
        let mut t = Tesseract { exe, tessdata, osd, lang: lang.into(), dpi, denoise: Denoise::Off, version, digest, model: String::new() };
        t.describe();
        Ok(t)
    }

    /// Sets the rendering resolution, clamped to 72-600.
    pub fn with_dpi(mut self, dpi: u32) -> Self {
        self.dpi = dpi.clamp(72, 600);
        self.describe();
        self
    }

    /// Sets the denoising mode.
    pub fn with_denoise(mut self, mode: Denoise) -> Self {
        self.denoise = mode;
        self.describe();
        self
    }

    fn describe(&mut self) {
        let (version, lang, digest, dpi) = (&self.version, &self.lang, &self.digest, self.dpi);
        self.model = format!(
            "tesseract {version} {lang}.traineddata@{digest} {dpi}dpi gray{}{}",
            match self.denoise {
                Denoise::Off => "",
                Denoise::Always => " +median",
                Denoise::Auto => " +median-if-speckled",
            },
            if self.osd.is_some() { " +osd-guard+skip" } else { "" }
        );
    }

    /// Identifies executable, model, resolution and options, for traces.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Resolution images should be rendered at.
    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// Reads an image as is.
    pub fn read(&self, image: &Gray) -> Result<Vec<Glyph>, Error> {
        let filter = match self.denoise {
            Denoise::Off => false,
            Denoise::Always => true,
            Denoise::Auto => image.speckle() > SPECKLE,
        };
        let tsv = if filter { self.recognize(&image.median3())? } else { self.recognize(image)? };
        Ok(clean(words_from_tsv(&tsv, self.dpi)))
    }

    /// Reads an image, trying other orientations when the upright reading is not credible.
    pub fn read_oriented(&self, image: &Gray) -> Result<Reading, Error> {
        let upright = self.read(image)?;
        let upright_score = confident_chars(&upright);
        let mut calls = 1;
        let vertical = mostly_vertical(&upright);
        if credible(&upright) && !vertical {
            return Ok(Reading { words: upright, turned: 0, confident_chars: upright_score, calls });
        }
        let candidates = if vertical {
            match flow(&upright) {
                Some(q) => vec![q, 4 - q],
                None => vec![1, 3],
            }
        } else {
            calls += 1;
            match self.orientation(image) {
                None | Some(0) => return Ok(Reading { words: upright, turned: 0, confident_chars: upright_score, calls }),
                Some(q) if q % 2 == 1 => vec![q, 2],
                Some(q) => vec![q],
            }
        };
        let k = 72.0 / self.dpi as f32;
        let (w, h) = (image.width as f32 * k, image.height as f32 * k);
        let mut best = if vertical { (f32::MIN, 0, upright) } else { (upright_score, 0, upright) };
        for (i, c) in candidates.into_iter().enumerate() {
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

    /// Quarter turns detected by Tesseract's OSD, if confident.
    pub fn orientation(&self, image: &Gray) -> Option<u32> {
        let osd = self.osd.as_ref()?;
        let out = self.run(&["--psm", "0"], osd, image).ok()?;
        let get = |k: &str| out.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.trim().parse::<f32>().ok());
        let (rotate, conf) = (get("Rotate:")?, get("Orientation confidence:")?);
        (conf >= OSD_MIN_CONFIDENCE).then_some((rotate as u32 / 90) % 4)
    }

    fn recognize(&self, image: &Gray) -> Result<String, Error> {
        let tsv = self.run(
            &["-l", &self.lang, "--psm", "3", "-c", "tessedit_create_tsv=1", "-c", "tessedit_create_txt=0"],
            &self.tessdata,
            image,
        )?;
        if !tsv.starts_with("level") {
            return Err(Error::tool(format!("tesseract returned no TSV: {:?}", tsv.chars().take(60).collect::<String>())));
        }
        Ok(tsv)
    }

    fn run(&self, args: &[&str], tessdata: &Path, image: &Gray) -> Result<String, Error> {
        let mut child = Command::new(&self.exe)
            .args(["stdin", "stdout", "--dpi", &self.dpi.to_string()])
            .args(args)
            .arg("--tessdata-dir")
            .arg(tessdata)
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Error::io(&self.exe, e))?;
        let mut stdin = child.stdin.take().ok_or_else(|| Error::tool("no stdin"))?;
        let data = image.to_pgm();
        let writer = std::thread::spawn(move || stdin.write_all(&data));
        let out = child.wait_with_output().map_err(|e| Error::io(&self.exe, e))?;
        writer.join().map_err(|_| Error::tool("writing to tesseract failed"))?.map_err(|e| Error::io(&self.exe, e))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.status.success() {
            return Err(Error::tool(String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(stdout + &String::from_utf8_lossy(&out.stderr))
    }
}

/// Merges OCR words into a geometry, dropping strokes that were parts of letters.
pub fn apply(g: &mut Geometry, words: Vec<Glyph>, mode: Mode) {
    g.strokes.retain(|s| !words.iter().any(|w| inside(&s.bbox, &w.bbox)));
    if mode == Mode::Replace {
        g.glyphs.clear();
    }
    g.glyphs.extend(words);
}

fn inside(a: &BBox, b: &BBox) -> bool {
    a.x0 >= b.x0 - 0.5 && a.x1 <= b.x1 + 0.5 && a.y0 >= b.y0 - 0.5 && a.y1 <= b.y1 + 0.5
}

const OSD_MIN_CONFIDENCE: f32 = 2.0;

const CREDIBLE_CHARS: f32 = 200.0;
const CREDIBLE_SHARE: f32 = 0.8;
const SURE: f32 = 0.85;

fn credible(words: &[Glyph]) -> bool {
    let all: f32 = words.iter().map(|g| g.text.chars().filter(|c| c.is_alphanumeric()).count() as f32).sum();
    let sure = confident_chars(words);
    sure >= CREDIBLE_CHARS && sure >= CREDIBLE_SHARE * all
}

fn mostly_vertical(words: &[Glyph]) -> bool {
    let long: Vec<&Glyph> = words.iter().filter(|g| g.text.chars().count() >= 3).collect();
    long.len() >= 5 && long.iter().filter(|g| g.bbox.height() > g.bbox.width()).count() * 2 > long.len()
}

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
    g.bbox = BBox {
        x0: r2(xs.iter().copied().fold(f32::MAX, f32::min)),
        y0: r2(ys.iter().copied().fold(f32::MAX, f32::min)),
        x1: r2(xs.iter().copied().fold(f32::MIN, f32::max)),
        y1: r2(ys.iter().copied().fold(f32::MIN, f32::max)),
    };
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

pub(crate) fn words_from_tsv(tsv: &str, dpi: u32) -> Vec<Glyph> {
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

const LEADER_NOISE: &str = ".,:;-_eéecmnrvwuiolstad1'´`";

pub(crate) fn clean(words: Vec<Glyph>) -> Vec<Glyph> {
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
        let w = words_from_tsv(TSV, 300).remove(0);
        let g = unrotate_word(w.clone(), 1, 100.0, 200.0);
        assert_eq!(g.angle, 270.0);
        assert_eq!((g.bbox.x0, g.bbox.y0, g.bbox.x1, g.bbox.y1), (144.0, 68.0, 156.0, 128.0));
        assert_eq!(unrotate_word(w.clone(), 0, 100.0, 200.0).bbox, w.bbox);
    }

    #[test]
    fn only_confident_alphanumerics_count_as_credible_text() {
        let w = words_from_tsv(TSV, 300);
        assert_eq!(confident_chars(&w), 6.0);
        assert!(!credible(&w), "6 confident characters are not enough");
        let many: Vec<Glyph> = (0..40).flat_map(|_| w[..1].to_vec()).collect();
        assert!(credible(&many), "240 confident and all sure");
        let mixed: Vec<Glyph> = many.iter().cloned().chain((0..30).map(|_| w[1].clone())).collect();
        assert!(!credible(&mixed), "too much doubtful text");
    }

    #[test]
    fn vertical_words_mean_a_turned_page() {
        let w = words_from_tsv(TSV, 300).remove(0);
        let turned =
            |g: &Glyph| Glyph { bbox: BBox { x0: g.bbox.x0, y0: g.bbox.y0, x1: g.bbox.x0 + 10.0, y1: g.bbox.y0 + 60.0 }, ..g.clone() };
        assert!(!mostly_vertical(&vec![w.clone(); 6]));
        assert!(mostly_vertical(&vec![turned(&w); 6]));
        assert!(!mostly_vertical(&vec![turned(&w); 3]), "too few words");
    }

    #[test]
    fn the_confidence_of_vertical_words_says_which_way_the_text_runs() {
        let w = words_from_tsv(TSV, 300).remove(0);
        let tall = |conf: f32| Glyph { bbox: BBox { x0: 100.0, y0: 0.0, x1: 110.0, y1: 60.0 }, confidence: conf, ..w.clone() };
        assert_eq!(flow(&vec![tall(0.95); 8]), Some(3), "legible: text runs down");
        assert_eq!(flow(&vec![tall(0.30); 8]), Some(1), "garbage: Tesseract read them upside down, text runs up");
        let half: Vec<Glyph> = (0..8).map(|i| tall(if i % 2 == 0 { 0.95 } else { 0.3 })).collect();
        assert_eq!(flow(&half), None, "ambiguous: both sides are tried");
        assert_eq!(flow(&vec![tall(0.95); 3]), None, "too few words");
    }

    #[test]
    fn tsv_words_become_glyphs_in_points_with_confidence() {
        let w = words_from_tsv(TSV, 300);
        assert_eq!(w.len(), 2, "only level 5 with text");
        assert_eq!(w[0].text, "ACTIVO");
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
        let out = clean(vec![
            word("|"),
            word("||"),
            word("EFECTIVO..................e.eeeeemeene"),
            word("..............eercereereereevecvecerene"),
            word("Total....1.234.567"),
        ]);
        let texts: Vec<&str> = out.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(texts, ["EFECTIVO", "Total....1.234.567"]);
        assert!(out[0].bbox.x1 < 30.0, "the box is trimmed: {:?}", out[0].bbox);
    }

    #[test]
    fn replacing_drops_native_text_and_strokes_inside_words() {
        let mut g = Geometry::new(200.0, 200.0);
        g.glyphs.push(Glyph { source: Source::Native, ..word("garbage") });
        g.strokes.push(crate::ir::Stroke {
            bbox: BBox { x0: 10.0, y0: 2.0, x1: 10.6, y1: 9.0 },
            horizontal: false,
            filled: true,
            color: BLACK,
        });
        g.strokes.push(crate::ir::Stroke {
            bbox: BBox { x0: 150.0, y0: 2.0, x1: 190.0, y1: 3.0 },
            horizontal: true,
            filled: true,
            color: BLACK,
        });
        apply(&mut g, vec![word("ACTIVO")], Mode::Replace);
        assert_eq!(g.glyphs.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["ACTIVO"]);
        assert_eq!(g.strokes.len(), 1, "the stroke inside the word was part of a letter");
    }
}

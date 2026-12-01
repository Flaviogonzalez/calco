use lopdf::{Dictionary, Document, Encoding, Object};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const MAX_CODES: usize = 1 << 16;
const COLLISION_RATIO: f64 = 0.25;
const MIN_CODES: usize = 16;

/// How a font's `ToUnicode` map assigns codes.
#[derive(Debug, Clone, PartialEq)]
pub struct FontMap {
    /// Font name.
    pub name: String,
    /// Codes mapped.
    pub codes: usize,
    /// Codes that share their text with another code.
    pub collided: usize,
}

impl FontMap {
    /// Collided over mapped codes.
    pub fn collision_ratio(&self) -> f64 {
        if self.codes == 0 { 0.0 } else { self.collided as f64 / self.codes as f64 }
    }

    /// Whether so many codes collide that the map cannot be trusted.
    pub fn collides(&self) -> bool {
        self.codes >= MIN_CODES && self.collision_ratio() >= COLLISION_RATIO
    }
}

/// Fonts whose `ToUnicode` maps cannot be trusted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CollidedFonts(BTreeSet<String>);

impl CollidedFonts {
    /// Collects fonts whose every map collides.
    pub fn from_maps(maps: &[FontMap]) -> Self {
        let mut by_name: BTreeMap<String, bool> = BTreeMap::new();
        for m in maps {
            *by_name.entry(normalize(&m.name)).or_insert(true) &= m.collides();
        }
        CollidedFonts(by_name.into_iter().filter(|(_, all)| *all).map(|(n, _)| n).collect())
    }

    /// Whether a font (subset prefix ignored) is in the set.
    pub fn contains(&self, font: &str) -> bool {
        self.0.contains(&normalize(font))
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Counts visible glyphs drawn with a collided font.
pub fn collided_glyphs(g: &crate::ir::Geometry, fonts: &CollidedFonts) -> usize {
    if fonts.is_empty() {
        return 0;
    }
    g.glyphs.iter().filter(|x| !x.text.trim().is_empty() && fonts.contains(&x.font)).count()
}

fn normalize(name: &str) -> String {
    let name = match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    };
    let name = name.strip_suffix("-Identity-H").or_else(|| name.strip_suffix("-Identity-V")).unwrap_or(name);
    name.to_string()
}

/// Reads every font's `ToUnicode` map from a PDF.
pub fn font_maps(bytes: &[u8]) -> Vec<FontMap> {
    Document::load_mem(bytes).map(|d| font_maps_of(&d)).unwrap_or_default()
}

pub fn font_maps_of(doc: &Document) -> Vec<FontMap> {
    let mut out: Vec<FontMap> =
        doc.objects.values().filter_map(|o| o.as_dict().ok()).filter(|d| d.has_type(b"Font")).filter_map(|d| font_map(doc, d)).collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn font_map(doc: &Document, font: &Dictionary) -> Option<FontMap> {
    let to_unicode = font.get(b"ToUnicode").ok()?;
    let mut only = Dictionary::new();
    only.set("Type", Object::Name(b"Font".to_vec()));
    only.set("ToUnicode", to_unicode.clone());
    let Ok(Encoding::UnicodeMapEncoding(cmap)) = only.get_font_encoding(doc) else { return None };

    let mut by_char: HashMap<String, usize> = HashMap::new();
    let mut codes = 0;
    'maps: for (i, ranges) in cmap.bf_ranges.iter().enumerate() {
        for (range, _) in ranges.iter() {
            for code in range.clone() {
                if codes >= MAX_CODES {
                    break 'maps;
                }
                let Some(units) = cmap.get(code, i as u8 + 1) else { continue };
                let text = String::from_utf16_lossy(&units);
                if text.trim().is_empty() {
                    continue;
                }
                codes += 1;
                *by_char.entry(text).or_default() += 1;
            }
        }
    }
    let collided = by_char.values().filter(|&&n| n > 1).sum();
    let name = font.get(b"BaseFont").and_then(Object::as_name).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
    Some(FontMap { name, codes, collided })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(name: &str, codes: usize, collided: usize) -> FontMap {
        FontMap { name: name.into(), codes, collided }
    }

    #[test]
    fn names_match_without_subset_or_encoding() {
        let c = CollidedFonts::from_maps(&[map("*Tahoma-Bold-12356-Identity-H", 362, 284), map("ABCDEF+Arial", 40, 20)]);
        assert!(c.contains("*Tahoma-Bold-12356"));
        assert!(c.contains("Arial"));
        assert!(c.contains("XYZABC+Arial"));
        assert!(!c.contains("Tahoma"));
    }

    #[test]
    fn a_healthy_font_with_the_same_name_keeps_it_out() {
        let c = CollidedFonts::from_maps(&[map("AAAAAA+Cambria,Bold", 40, 20), map("BBBBBB+Cambria,Bold", 40, 0)]);
        assert!(c.is_empty());
    }

    #[test]
    fn few_codes_or_few_collisions_are_not_enough() {
        assert!(!map("F", 10, 8).collides());
        assert!(!map("F", 38, 6).collides());
        assert!(map("F", 29, 15).collides());
    }

    #[test]
    fn two_codes_per_letter_collide() {
        let pdf = crate::pdf::fixtures::pdf_with_to_unicode(crate::pdf::fixtures::COLLIDING_TO_UNICODE);
        let maps = font_maps(&pdf);
        assert_eq!(maps, vec![FontMap { name: "ABCDEF+Broken".into(), codes: 32, collided: 32 }]);
        assert!(CollidedFonts::from_maps(&maps).contains("Broken"));
    }
}

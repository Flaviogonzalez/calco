//! `word/numbering.xml`: cómo se numera cada nivel de cada lista.
//!
//! Un párrafo de lista dice `numId` e `ilvl`; el `numId` apunta a una definición abstracta
//! (`abstractNum`) con un `lvl` por nivel: el formato (`numFmt`), el texto del marcador
//! (`lvlText`, como `%1)`) y el número inicial, que el `num` puede pisar.

use crate::xml::El;
use ir::{Delimiter, Numbering};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub numbering: Numbering,
    pub delimiter: Delimiter,
    pub start: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Lists {
    /// `abstractNumId` → niveles.
    abstracts: HashMap<String, HashMap<u8, Level>>,
    /// `numId` → (`abstractNumId`, comienzos pisados por nivel).
    nums: HashMap<String, (String, HashMap<u8, u32>)>,
}

fn level(lvl: &El) -> Level {
    let fmt = lvl.child("numFmt").and_then(|f| f.attr("val")).unwrap_or("decimal");
    let numbering = match fmt {
        "bullet" | "none" => Numbering::Bullet,
        "lowerLetter" => Numbering::LowerAlpha,
        "upperLetter" => Numbering::UpperAlpha,
        "lowerRoman" => Numbering::LowerRoman,
        "upperRoman" => Numbering::UpperRoman,
        _ => Numbering::Decimal,
    };
    let text = lvl.child("lvlText").and_then(|t| t.attr("val")).unwrap_or("");
    let delimiter = if numbering == Numbering::Bullet {
        Delimiter::None
    } else if text.starts_with('(') && text.ends_with(')') {
        Delimiter::Parens
    } else if text.ends_with(')') {
        Delimiter::Paren
    } else if text.ends_with('.') {
        Delimiter::Period
    } else {
        Delimiter::None
    };
    let start = lvl.child("start").and_then(|s| s.attr("val")?.parse().ok()).unwrap_or(1);
    Level { numbering, delimiter, start }
}

impl Lists {
    pub fn parse(root: &El) -> Self {
        let mut l = Lists::default();
        for a in root.els().filter(|e| e.name == "abstractNum") {
            let Some(id) = a.attr("abstractNumId") else { continue };
            let levels = a.els().filter(|e| e.name == "lvl").filter_map(|lv| Some((lv.attr("ilvl")?.parse().ok()?, level(lv)))).collect();
            l.abstracts.insert(id.to_string(), levels);
        }
        for n in root.els().filter(|e| e.name == "num") {
            let (Some(id), Some(abs)) = (n.attr("numId"), n.child("abstractNumId").and_then(|a| a.attr("val"))) else { continue };
            let overrides = n
                .els()
                .filter(|e| e.name == "lvlOverride")
                .filter_map(|o| Some((o.attr("ilvl")?.parse().ok()?, o.child("startOverride")?.attr("val")?.parse().ok()?)))
                .collect();
            l.nums.insert(id.to_string(), (abs.to_string(), overrides));
        }
        l
    }

    /// El nivel `ilvl` de la lista `num_id`; `numId` 0 quita la numeración.
    pub fn level(&self, num_id: &str, ilvl: u8) -> Option<Level> {
        if num_id == "0" {
            return None;
        }
        let (abs, overrides) = self.nums.get(num_id)?;
        let mut lv = *self.abstracts.get(abs)?.get(&ilvl)?;
        if let Some(&s) = overrides.get(&ilvl) {
            lv.start = s;
        }
        Some(lv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    #[test]
    fn levels_have_format_delimiter_and_start() {
        let xml = r#"<w:numbering xmlns:w="x">
            <w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1)"/></w:lvl>
              <w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl></w:abstractNum>
            <w:num w:numId="7"><w:abstractNumId w:val="3"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="4"/></w:lvlOverride></w:num>
        </w:numbering>"#;
        let l = Lists::parse(&parse(xml).unwrap());
        assert_eq!(l.level("7", 0), Some(Level { numbering: Numbering::LowerAlpha, delimiter: Delimiter::Paren, start: 4 }));
        assert_eq!(l.level("7", 1).unwrap().numbering, Numbering::Bullet);
        assert_eq!(l.level("0", 0), None);
    }
}

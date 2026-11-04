//! `word/styles.xml` y el tema: la hoja de estilos de Word, resuelta.
//!
//! Un formato de Word se arma por capas: los valores por defecto del documento
//! (`docDefaults`), la cadena de estilos de párrafo (`basedOn`), el estilo de carácter del
//! tramo y, encima, el formato directo. Cada capa dice solo lo que cambia ([`RunProps`],
//! [`ParaProps`]) y [`Styles`] las apila. Las fuentes del tema (`asciiTheme`) se resuelven
//! con `theme1.xml`.
//!
//! Word guarda el nombre de los estilos de fábrica en inglés aunque la interfaz esté en otro
//! idioma ("heading 1", "Title"), y el nivel de esquema (`outlineLvl`) en el estilo. Los dos
//! valen para el papel en la jerarquía.

use crate::xml::El;
use ir::{Align, Caps, CharFormat, Indent, ParagraphFormat, Script, Style, StyleKind, StyleOrigin};
use ir::Role;
use std::collections::HashMap;

/// Lo que Word usa si el documento no declara nada: Times New Roman de 10 puntos.
const WORD_FONT: &str = "Times New Roman";
const WORD_SIZE: f32 = 10.0;

/// `<w:b/>`, `<w:b w:val="1"/>`: un interruptor de Word. Sin `val` es verdadero.
pub fn toggle(e: &El) -> bool {
    !matches!(e.attr("val"), Some("0" | "false" | "off" | "none"))
}

fn twips(e: Option<&El>, attr: &str) -> Option<f32> {
    e?.attr(attr)?.parse::<f32>().ok().map(|v| v / 20.0)
}

/// Lo que una capa dice del formato de un carácter.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunProps {
    font: Option<String>,
    /// `minor` o `major`: la fuente del tema.
    theme_font: Option<String>,
    size: Option<f32>,
    /// `None` dentro: `auto`, el negro de Word.
    color: Option<Option<String>>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    script: Option<Script>,
    caps: Option<Caps>,
    highlight: Option<Option<String>>,
    pub style: Option<String>,
}

/// Los colores con nombre de `w:highlight`.
fn highlight_color(name: &str) -> Option<String> {
    let hex = match name {
        "yellow" => "FFFF00",
        "green" => "00FF00",
        "cyan" => "00FFFF",
        "magenta" => "FF00FF",
        "blue" => "0000FF",
        "red" => "FF0000",
        "darkBlue" => "000080",
        "darkCyan" => "008080",
        "darkGreen" => "008000",
        "darkMagenta" => "800080",
        "darkRed" => "800000",
        "darkYellow" => "808000",
        "darkGray" => "808080",
        "lightGray" => "C0C0C0",
        "black" => "000000",
        "white" => "FFFFFF",
        _ => return None,
    };
    Some(format!("#{hex}"))
}

/// `FF0000` → `#FF0000`; `auto` y lo que no es un color, nada.
fn color(v: &str) -> Option<String> {
    (v.len() == 6 && v.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("#{}", v.to_ascii_uppercase()))
}

impl RunProps {
    pub fn parse(rpr: Option<&El>) -> Self {
        let Some(r) = rpr else { return RunProps::default() };
        let fonts = r.child("rFonts");
        let theme = fonts.and_then(|f| f.attr("asciiTheme").or(f.attr("hAnsiTheme"))).map(|t| if t.starts_with("major") { "major" } else { "minor" }.to_string());
        let shd = r.child("shd").and_then(|s| s.attr("fill")).map(color);
        RunProps {
            font: fonts.and_then(|f| f.attr("ascii").or(f.attr("hAnsi"))).map(String::from),
            theme_font: theme,
            size: r.child("sz").and_then(|s| s.attr("val")?.parse::<f32>().ok()).map(|v| v / 2.0),
            color: r.child("color").and_then(|c| c.attr("val")).map(color),
            bold: r.child("b").map(toggle),
            italic: r.child("i").map(toggle),
            underline: r.child("u").map(|u| !matches!(u.attr("val"), Some("none") | None) || u.attr("val").is_none()),
            strike: r.child("strike").map(toggle).or(r.child("dstrike").map(toggle)),
            script: r.child("vertAlign").and_then(|v| v.attr("val")).map(|v| match v {
                "superscript" => Script::Super,
                "subscript" => Script::Sub,
                _ => Script::Normal,
            }),
            caps: match (r.child("smallCaps").map(toggle), r.child("caps").map(toggle)) {
                (_, Some(true)) => Some(Caps::All),
                (Some(true), _) => Some(Caps::Small),
                (Some(false), _) | (_, Some(false)) => Some(Caps::Normal),
                _ => None,
            },
            highlight: r.child("highlight").and_then(|h| h.attr("val")).map(highlight_color).or(shd),
            style: r.child("rStyle").and_then(|s| s.attr("val")).map(String::from),
        }
    }

    /// `over` encima de `self`.
    fn overlay(&mut self, over: &RunProps) {
        macro_rules! take {
            ($($f:ident),*) => { $( if over.$f.is_some() { self.$f = over.$f.clone(); } )* };
        }
        if over.font.is_some() {
            self.font = over.font.clone();
            self.theme_font = None;
        }
        if over.theme_font.is_some() {
            self.theme_font = over.theme_font.clone();
            self.font = None;
        }
        take!(size, color, bold, italic, underline, strike, script, caps, highlight);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineSpacing {
    /// Múltiplo del interlineado sencillo (`lineRule="auto"`).
    Multiple(f32),
    /// En puntos (`exact` o `atLeast`).
    Points(f32),
}

/// Lo que una capa dice del formato de un párrafo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParaProps {
    align: Option<Align>,
    left: Option<f32>,
    right: Option<f32>,
    first_line: Option<f32>,
    before: Option<f32>,
    after: Option<f32>,
    line: Option<LineSpacing>,
    pub outline: Option<u8>,
    /// `(numId, ilvl)`.
    pub numbering: Option<(String, u8)>,
}

impl ParaProps {
    pub fn parse(ppr: Option<&El>) -> Self {
        let Some(p) = ppr else { return ParaProps::default() };
        let ind = p.child("ind");
        let spacing = p.child("spacing");
        let first_line = twips(ind, "firstLine").or_else(|| twips(ind, "hanging").map(|h| -h));
        let line = spacing.and_then(|s| {
            let v: f32 = s.attr("line")?.parse().ok()?;
            Some(match s.attr("lineRule") {
                Some("exact" | "atLeast") => LineSpacing::Points(v / 20.0),
                _ => LineSpacing::Multiple(v / 240.0),
            })
        });
        let num = p.child("numPr").and_then(|n| {
            let id = n.child("numId")?.attr("val")?.to_string();
            let level = n.child("ilvl").and_then(|l| l.attr("val")?.parse().ok()).unwrap_or(0);
            Some((id, level))
        });
        ParaProps {
            align: p.child("jc").and_then(|j| j.attr("val")).map(|v| match v {
                "center" => Align::Center,
                "right" | "end" => Align::Right,
                "both" | "distribute" => Align::Justify,
                _ => Align::Left,
            }),
            left: twips(ind, "left").or_else(|| twips(ind, "start")),
            right: twips(ind, "right").or_else(|| twips(ind, "end")),
            first_line,
            before: twips(spacing, "before"),
            after: twips(spacing, "after"),
            line,
            outline: p.child("outlineLvl").and_then(|o| o.attr("val")?.parse().ok()),
            numbering: num,
        }
    }

    /// `over` encima de `self`.
    pub fn overlay(&mut self, over: &ParaProps) {
        macro_rules! take {
            ($($f:ident),*) => { $( if over.$f.is_some() { self.$f = over.$f.clone(); } )* };
        }
        take!(align, left, right, first_line, before, after, line, outline, numbering);
    }
}

#[derive(Debug, Clone)]
struct RawStyle {
    name: String,
    kind: StyleKind,
    based_on: Option<String>,
    para: ParaProps,
    run: RunProps,
}

/// Las fuentes del tema: (menor, mayor), la de cuerpo y la de títulos.
#[derive(Debug, Clone, Default)]
pub struct Theme {
    minor: Option<String>,
    major: Option<String>,
}

impl Theme {
    pub fn parse(root: &El) -> Self {
        let mut fonts = Vec::new();
        root.find_all("fontScheme", &mut fonts);
        let latin = |name: &str| {
            let f = fonts.first()?.child(name)?.child("latin")?.attr("typeface")?;
            (!f.is_empty()).then(|| f.to_string())
        };
        Theme { minor: latin("minorFont"), major: latin("majorFont") }
    }
}

/// La hoja de estilos de Word.
#[derive(Debug, Clone, Default)]
pub struct Styles {
    by_id: HashMap<String, RawStyle>,
    /// En el orden del archivo.
    order: Vec<String>,
    default_run: RunProps,
    default_para: ParaProps,
    default_paragraph: Option<String>,
    theme: Theme,
}

impl Styles {
    pub fn parse(root: &El, theme: Theme) -> Self {
        let defaults = root.child("docDefaults");
        let mut s = Styles {
            default_run: RunProps::parse(defaults.and_then(|d| d.child("rPrDefault")?.child("rPr"))),
            default_para: ParaProps::parse(defaults.and_then(|d| d.child("pPrDefault")?.child("pPr"))),
            theme,
            ..Default::default()
        };
        for e in root.els().filter(|e| e.name == "style") {
            let Some(id) = e.attr("styleId") else { continue };
            let kind = match e.attr("type") {
                Some("paragraph") => StyleKind::Paragraph,
                Some("character") => StyleKind::Character,
                Some("table") => StyleKind::Table,
                _ => continue,
            };
            if kind == StyleKind::Paragraph && e.attr("default").is_some_and(|d| d == "1" || d == "true") {
                s.default_paragraph = Some(id.to_string());
            }
            let style = RawStyle {
                name: e.child("name").and_then(|n| n.attr("val")).unwrap_or(id).to_string(),
                kind,
                based_on: e.child("basedOn").and_then(|b| b.attr("val")).map(str::to_string),
                para: ParaProps::parse(e.child("pPr")),
                run: RunProps::parse(e.child("rPr")),
            };
            s.order.push(id.to_string());
            s.by_id.insert(id.to_string(), style);
        }
        s
    }

    /// Un documento sin `styles.xml`: un solo estilo, el Normal de Word.
    pub fn plain(theme: Theme) -> Self {
        let mut s = Styles { theme, ..Default::default() };
        s.by_id.insert("Normal".into(), RawStyle { name: "Normal".into(), kind: StyleKind::Paragraph, based_on: None, para: ParaProps::default(), run: RunProps::default() });
        s.order.push("Normal".into());
        s.default_paragraph = Some("Normal".into());
        s
    }

    pub fn exists(&self, id: &str) -> bool {
        self.by_id.contains_key(id)
    }

    /// El estilo de párrafo de un `pStyle`: el que nombra si existe; si no, el por defecto.
    pub fn paragraph_style(&self, id: Option<&str>) -> String {
        id.filter(|i| self.exists(i)).or(self.default_paragraph.as_deref()).map(String::from).or_else(|| self.order.first().cloned()).unwrap_or_else(|| "Normal".into())
    }

    /// El estilo y los que hereda, del más lejano al más cercano (con tope contra ciclos).
    fn chain(&self, id: &str) -> Vec<&RawStyle> {
        let mut out = Vec::new();
        let mut next = Some(id);
        while let Some(i) = next {
            let Some(s) = self.by_id.get(i) else { break };
            out.push(s);
            next = s.based_on.as_deref();
            if out.len() >= 16 {
                break;
            }
        }
        out.reverse();
        out
    }

    /// El formato de párrafo y de carácter que pone un estilo de párrafo, sobre los valores
    /// por defecto.
    pub fn paragraph_layers(&self, style: &str) -> (ParaProps, RunProps) {
        let mut p = self.default_para.clone();
        let mut r = self.default_run.clone();
        for s in self.chain(style) {
            p.overlay(&s.para);
            r.overlay(&s.run);
        }
        (p, r)
    }

    /// El formato de un carácter: el del párrafo, su estilo de carácter y el formato directo.
    pub fn run_format(&self, paragraph: &RunProps, direct: &RunProps) -> CharFormat {
        let mut r = paragraph.clone();
        if let Some(cs) = &direct.style {
            for s in self.chain(cs) {
                r.overlay(&s.run);
            }
        }
        r.overlay(direct);
        self.resolve_run(&r)
    }

    pub fn resolve_run(&self, r: &RunProps) -> CharFormat {
        let theme = match r.theme_font.as_deref() {
            Some("major") => self.theme.major.clone(),
            Some(_) => self.theme.minor.clone(),
            None => None,
        };
        CharFormat {
            font: r.font.clone().or(theme).or_else(|| self.theme.minor.clone()).unwrap_or_else(|| WORD_FONT.into()),
            size: r.size.unwrap_or(WORD_SIZE),
            color: r.color.clone().flatten().unwrap_or_else(|| "#000000".into()),
            bold: r.bold.unwrap_or(false),
            italic: r.italic.unwrap_or(false),
            underline: r.underline.unwrap_or(false),
            strike: r.strike.unwrap_or(false),
            script: r.script.unwrap_or_default(),
            caps: r.caps.unwrap_or_default(),
            highlight: r.highlight.clone().flatten(),
        }
    }

    /// `size` es el tamaño dominante del párrafo, para llevar un interlineado en puntos a un
    /// múltiplo. El interlineado sencillo de Word es 1,15 veces el tamaño.
    pub fn resolve_para(&self, p: &ParaProps, size: f32) -> ParagraphFormat {
        let line_height = match p.line {
            Some(LineSpacing::Multiple(m)) => m * 1.15,
            Some(LineSpacing::Points(pt)) => pt / size.max(1.0),
            None => 1.15,
        };
        ParagraphFormat {
            align: p.align.unwrap_or_default(),
            indent: Indent { left: p.left.unwrap_or(0.0), right: p.right.unwrap_or(0.0), first_line: p.first_line.unwrap_or(0.0) },
            space_before: p.before.unwrap_or(0.0),
            space_after: p.after.unwrap_or(0.0),
            line_height: (line_height * 100.0).round() / 100.0,
        }
    }

    /// El papel que declara el estilo: título, subtítulo o encabezado de un nivel.
    pub fn role(&self, id: &str) -> Option<Role> {
        for s in self.chain(id).into_iter().rev() {
            match s.name.to_lowercase().as_str() {
                "title" => return Some(Role::Title),
                "subtitle" => return Some(Role::Subtitle),
                n => {
                    if let Some(l) = n.strip_prefix("heading ").and_then(|l| l.parse::<u8>().ok()) {
                        return Some(Role::Heading(l));
                    }
                }
            }
            // `outlineLvl` va de 0 a 8; 9 es texto de cuerpo.
            if let Some(l) = s.para.outline {
                return (l < 9).then_some(Role::Heading(l + 1));
            }
        }
        None
    }

    /// Si el estilo es una leyenda ("caption").
    pub fn is_caption(&self, id: &str) -> bool {
        self.chain(id).iter().rev().any(|s| s.name.eq_ignore_ascii_case("caption"))
    }

    /// La hoja para el contrato: cada estilo con su formato resuelto.
    pub fn to_contract(&self) -> Vec<Style> {
        self.order
            .iter()
            .map(|id| {
                let s = &self.by_id[id];
                let (p, r) = match s.kind {
                    StyleKind::Character => {
                        let mut r = self.default_run.clone();
                        for c in self.chain(id) {
                            r.overlay(&c.run);
                        }
                        (self.default_para.clone(), r)
                    }
                    _ => self.paragraph_layers(id),
                };
                let char = self.resolve_run(&r);
                let format = self.resolve_para(&p, char.size);
                let based_on = s.based_on.clone().filter(|b| self.exists(b));
                Style { id: id.clone(), name: s.name.clone(), kind: s.kind, based_on, origin: StyleOrigin::Declared, format, char }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    const STYLES: &str = r#"<w:styles xmlns:w="x">
        <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi"/><w:sz w:val="22"/></w:rPr></w:rPrDefault>
          <w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
        <w:style w:type="paragraph" w:styleId="Ttulo1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:jc w:val="center"/></w:pPr><w:rPr><w:rFonts w:ascii="Arial"/><w:b/><w:color w:val="2f5496"/><w:sz w:val="32"/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Nota"><w:name w:val="Nota"/><w:basedOn w:val="Ttulo1"/><w:rPr><w:b w:val="0"/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Seccion"><w:name w:val="Sección"/><w:pPr><w:outlineLvl w:val="2"/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Titulo"><w:name w:val="Title"/></w:style>
        <w:style w:type="character" w:styleId="Fuerte"><w:name w:val="Strong"/><w:rPr><w:b/><w:i/></w:rPr></w:style>
    </w:styles>"#;

    fn styles() -> Styles {
        let theme = Theme { minor: Some("Calibri".into()), major: Some("Calibri Light".into()) };
        Styles::parse(&parse(STYLES).unwrap(), theme)
    }

    #[test]
    fn roles_by_name_or_outline_level_and_inherited() {
        let s = styles();
        assert_eq!(s.role("Ttulo1"), Some(Role::Heading(1)), "el nombre de fábrica va en inglés");
        assert_eq!(s.role("Nota"), Some(Role::Heading(1)), "heredado por basedOn");
        assert_eq!(s.role("Seccion"), Some(Role::Heading(3)), "outlineLvl 2 es el tercer nivel");
        assert_eq!(s.role("Titulo"), Some(Role::Title));
        assert_eq!(s.role("Normal"), None);
    }

    #[test]
    fn formats_stack_defaults_styles_and_direct_formatting() {
        let s = styles();
        let (p, r) = s.paragraph_layers("Nota");
        let f = s.run_format(&r, &RunProps::default());
        assert_eq!((f.font.as_str(), f.size, f.bold, f.color.as_str()), ("Arial", 16.0, false, "#2F5496"));
        assert_eq!(s.resolve_para(&p, f.size).align, Align::Center);
        // El cuerpo usa la fuente del tema y el interlineado de los valores por defecto.
        let (p, r) = s.paragraph_layers("Normal");
        let f = s.run_format(&r, &RunProps::default());
        assert_eq!((f.font.as_str(), f.size), ("Calibri", 11.0));
        let pf = s.resolve_para(&p, f.size);
        assert_eq!((pf.space_after, pf.line_height), (8.0, 1.24));
        // Un estilo de carácter y el formato directo encima.
        let direct = RunProps { style: Some("Fuerte".into()), italic: Some(false), ..Default::default() };
        let f = s.run_format(&r, &direct);
        assert!(f.bold && !f.italic);
    }

    #[test]
    fn the_sheet_for_the_contract_keeps_every_style_resolved() {
        let sheet = styles().to_contract();
        assert_eq!(sheet.len(), 6);
        let nota = sheet.iter().find(|s| s.id == "Nota").unwrap();
        assert_eq!((nota.based_on.as_deref(), nota.char.size, nota.origin), (Some("Ttulo1"), 16.0, StyleOrigin::Declared));
        assert_eq!(sheet.iter().find(|s| s.id == "Fuerte").unwrap().kind, StyleKind::Character);
    }
}

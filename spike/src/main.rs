// Spike: qué expone pdfium de una página, y si alcanza para la IR geométrica.
//
//   spike pages <pdf>              índice de página + primera línea de texto
//   spike dump  <pdf> <página> [lines]   resumen de objetos + IR v0 y tabla en out/
//   spike census <carpeta>         medidas por PDF y por página en out/census-*.jsonl

mod census;
mod ir;
mod lines;
mod rot;
mod table;
mod ops;

use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};

fn pdfium() -> Pdfium {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium/bin/");
    let lib = Pdfium::pdfium_platform_library_name_at_path(&dir);
    Pdfium::new(Pdfium::bind_to_library(lib).expect("no se pudo cargar pdfium.dll"))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("pages") => pages(&args[2]),
        Some("rot") => rot::run(&pdfium(), &args[2]),
        Some("census") => census::run(&pdfium(), &args[2]),
        Some("tags") => {
            println!("{:?}", ops::struct_types(&args[2]));
            for (pg, rows) in ops::tagged_tables(&args[2]) {
                println!("  Table en página {pg:?}: {} filas, celdas por fila {rows:?}", rows.len());
            }
        }
        Some("dump") => dump(&args[2], args[3].parse().expect("página (base 1)"), args.get(4).map(String::as_str)),
        _ => eprintln!("uso: spike pages <pdf> | spike dump <pdf> <página>"),
    }
}

fn pages(path: &str) {
    let pdfium = pdfium();
    let doc = pdfium.load_pdf_from_file(path, None).unwrap();
    for (i, page) in doc.pages().iter().enumerate() {
        let text = page.text().map(|t| t.all()).unwrap_or_default();
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        let first: String = lines.find(|l| l.contains("ESTADO") || l.contains("NOTA")).unwrap_or("").chars().take(90).collect();
        println!("{:>3}  {}", i + 1, first);
    }
}

fn dump(path: &str, page_no: u16, view: Option<&str>) {
    let pdfium = pdfium();
    let doc = pdfium.load_pdf_from_file(path, None).unwrap();
    let page = doc.pages().get(page_no as i32 - 1).unwrap();
    let ir = ir::extract(&page);

    let n_ops = ops::text_show_ops(path, page_no as u32);
    let chars_visible = ir.glyphs.iter().filter(|g| !g.generated).count();
    println!("página {page_no}: {:.0}×{:.0} pt", ir.width, ir.height);
    println!("  glifos              {chars_visible} (+{} espacios generados por pdfium)", ir.glyphs.len() - chars_visible);
    println!("  objetos de texto    {}", ir.text_objects);
    println!("  operadores Tj/TJ    {n_ops}   (lopdf, content stream de la página)");
    println!("  chars / operador    {:.1}", chars_visible as f32 / n_ops.max(1) as f32);
    println!("  trazos              {} ({} horizontales finos)", ir.rules.len(), ir.rules.iter().filter(|r| r.horizontal).count());
    println!("  imágenes            {}", ir.images.len());
    let fonts: std::collections::BTreeSet<_> = ir.glyphs.iter().map(|g| (g.font.as_str(), g.weight)).collect();
    println!("  fuentes             {fonts:?}");

    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out");
    std::fs::create_dir_all(&out).unwrap();
    let file = out.join(format!("ir-p{page_no}.json"));
    std::fs::write(&file, serde_json::to_string_pretty(&ir).unwrap()).unwrap();
    println!("  → {}", file.display());

    let lines = lines::build(&ir);
    if view == Some("lines") {
        println!();
        for l in &lines {
            let words: Vec<String> = l.words.iter().map(|w| format!("{}@{:.0}-{:.0}{}", w.text, w.bbox.x0, w.bbox.x1, if w.bold { "*" } else { "" })).collect();
            println!("{:6.1}  {}", l.baseline, words.join("  "));
        }
        return;
    }
    let Some(t) = table::detect(&ir, &lines) else {
        println!("
  sin tabla");
        return;
    };
    println!("
tabla: {} filas de cabecera, {} filas, bbox {:?}", t.header.len(), t.rows.len(), t.bbox);
    let show = |c: &Option<table::Cell>| match c {
        None => "·".to_string(),
        Some(table::Cell::Text(s)) => format!("{s:?}"),
        Some(table::Cell::Num { num }) => format!("{num}"),
        Some(table::Cell::Date { date }) => format!("<{date}>"),
    };
    for h in &t.header {
        println!("  H  {}", h.iter().map(show).collect::<Vec<_>>().join(" | "));
    }
    for r in &t.rows {
        let s = &r.style;
        let flags = format!("{}{}{}", if s.bold { "B" } else { " " }, if s.double_rule_above { "=" } else if s.rule_above { "-" } else { " " }, s.indent);
        println!("  {flags}  {}", r.cells.iter().map(show).collect::<Vec<_>>().join(" | "));
    }
    println!("  trazos debajo de la última fila: {}", t.rule_below_last);
    let file = out.join(format!("table-p{page_no}.json"));
    std::fs::write(&file, serde_json::to_string_pretty(&t).unwrap()).unwrap();
    println!("  → {}", file.display());
}

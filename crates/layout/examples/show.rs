//! Muestra el layout de páginas de un PDF como texto, para depurar.
//!
//!   cargo run -p layout --example show -- <pdf> [página base 1]...
//!   cargo run -p layout --example show -- <store> <document.ready.jsonl> <origen> <página base 1>
//!
//! La segunda forma lee la IR ya guardada (con OCR, si la página lo tuvo). Con `--lines`
//! muestra las líneas como las arma Layout, con la posición de cada palabra. Para ver por qué
//! Layout decidió lo que decidió, `engine debug`.

use ir::{Block, Cell, Row, SurfaceGeometry, Value};

fn show(c: Option<&Cell>) -> String {
    match c {
        None => "·".into(),
        Some(c) => {
            let v = match &c.value {
                Some(Value::Num(n)) => format!("#{n}"),
                Some(Value::Date(d)) => format!("<{d}>"),
                Some(Value::Percent(p)) => format!("{p}%"),
                Some(Value::Money { num, currency }) => format!("{currency}#{num}"),
                None => format!("{:?}", c.text),
            };
            let span = if c.col_span > 1 { format!("×{}", c.col_span) } else { String::new() };
            let conf = c.confidence.filter(|&x| x < 0.8).map(|x| format!("?{x:.2}")).unwrap_or_default();
            format!("{v}{span}{conf}")
        }
    }
}

/// Una fila con una entrada por columna: `·` donde no hay celda.
fn cells(r: &Row, n: usize) -> String {
    (0..n as u32).filter(|&c| !r.cells.iter().any(|x| x.col < c && c < x.col + x.col_span)).map(|c| show(r.cells.iter().find(|x| x.col == c))).collect::<Vec<_>>().join(" | ")
}

fn text(t: &ir::TextBlock) -> String {
    let s: String = t.text.chars().take(110).collect();
    let a = t.angle.map(|a| format!(" ∠{a}")).unwrap_or_default();
    let f = t.dominant().map(|f| format!(" [{} {}{}]", f.font, f.size, if f.bold { " B" } else { "" })).unwrap_or_default();
    format!("{s:?}{a}{f} {:?}", t.format.align)
}

fn block(b: &Block, indent: &str) {
    match b {
        Block::Heading(h) => println!("{indent}# h{} {}", h.level, text(&h.body)),
        Block::Paragraph(t) => println!("{indent}¶ {}", text(t)),
        Block::List(l) => {
            println!("{indent}☰ lista {:?} {:?} desde {}", l.numbering, l.delimiter, l.start);
            for i in &l.items {
                for b in i {
                    block(b, &format!("{indent}  · "));
                }
            }
        }
        Block::Figure(f) => println!("{indent}[figura {:?} {}]", f.source.regions, f.image.map(|h| h.to_string()).unwrap_or_default()),
        Block::Rule { .. } => println!("{indent}———"),
        Block::Gap { reason, .. } => println!("{indent}[hueco: {reason:?}]"),
        Block::Table(t) => {
            let n = t.columns.len();
            println!("{indent}┌ tabla {n} columnas {:?}, {} filas", t.columns.iter().map(|c| (c.align, c.width)).collect::<Vec<_>>(), t.rows.len());
            for h in &t.head {
                println!("{indent}│ H  {}", cells(h, n));
            }
            for r in &t.rows {
                let s = &r.format;
                let flags = format!("{}{}{}", if s.bold { "B" } else { " " }, ["", "-", "="].get(s.rules_above as usize).unwrap_or(&"≡"), s.indent);
                println!("{indent}│ {flags:4} {}", cells(r, n));
            }
            println!("{indent}└ rayas debajo: {}", t.rules_below);
        }
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let show_lines = args.iter().position(|a| a == "--lines").map(|i| args.remove(i)).is_some();
    let geometries: Vec<(i32, SurfaceGeometry)> = if args[0].to_lowercase().ends_with(".pdf") {
        let lib = adapter_pdf::load_pdfium().expect("pdfium");
        let doc = lib.pdfium.load_pdf_from_file(&args[0], None).expect("pdf");
        let pages: Vec<i32> = if args.len() > 1 { args[1..].iter().map(|a| a.parse().unwrap()).collect() } else { (1..=doc.pages().len()).collect() };
        pages.into_iter().map(|p| (p, adapter_pdf::extract(&doc.pages().get(p - 1).unwrap()).unwrap())).collect()
    } else {
        let store = store::Store::open(&args[0]).unwrap();
        let page: u32 = args[3].parse().unwrap();
        let g = layout::drawn_surfaces(&store, std::path::Path::new(&args[1]))
            .into_iter()
            .find(|g| g.origin.to_string() == args[2] && g.surface + 1 == page)
            .expect("página no encontrada");
        vec![(page as i32, store.get_json(&g.geometry).unwrap())]
    };
    for (p, g) in geometries {
        if show_lines {
            for l in layout::debug_lines(&g) {
                println!("{l}");
            }
            continue;
        }
        let l = layout::layout(&g, (p - 1) as u32, &layout::Profile::default());
        println!("=== página {p} ({} bloques, {} columnas)", l.blocks.len(), l.columns);
        for b in &l.blocks {
            block(b, "");
        }
    }
}

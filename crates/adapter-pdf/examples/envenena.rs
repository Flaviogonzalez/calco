//! ¿Un PDF deja a pdfium roto para los siguientes? Abre cada archivo en orden con la misma
//! instancia y cuenta las páginas que dice el documento contra las que entrega el iterador.
//!
//! cargo run --release -p adapter-pdf --example envenena -- a.pdf b.pdf ...

fn main() {
    let lib = adapter_pdf::load_pdfium().expect("pdfium");
    for p in std::env::args().skip(1) {
        let bytes = std::fs::read(&p).unwrap();
        match lib.pdfium.load_pdf_from_byte_slice(&bytes, None) {
            Ok(doc) => {
                let n = doc.pages().len();
                let it = doc.pages().iter().count();
                println!("{p}: {n} páginas, el iterador da {it}");
            }
            Err(e) => println!("{p}: no abre ({e:?})"),
        }
    }
}

use calco::tesseract::{self, Mode, Tesseract};
use calco::{normalize, pdf, signals};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: basic <pdf>")?;
    let bytes = std::fs::read(path)?;
    let pdfium = pdf::Pdfium::load()?;
    let ocr = Tesseract::discover("eng")?;
    let doc = pdf::Doc::open(&pdfium, &bytes)?;
    for i in 0..doc.pages() {
        let mut g = doc.geometry(i)?;
        let s = signals::measure(&g);
        if s.glyphs < 20 && s.image_cover > 0.5 {
            let read = ocr.read_oriented(&doc.render(i, ocr.dpi())?)?;
            tesseract::apply(&mut g, read.words, Mode::Add);
        }
        println!("{}", normalize::surface(&g).text());
    }
    Ok(())
}

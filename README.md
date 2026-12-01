# calco

calco is a Rust library and command-line tool that reads PDFs into text with positions: every
word comes out with its bounding box, font, size and color, grouped into lines.

Some PDFs carry real text, and calco extracts it with [pdfium](https://pdfium.googlesource.com/pdfium/).
Others are scans (pictures of pages) or have text that cannot be copied correctly, and for those
calco runs [Tesseract](https://github.com/tesseract-ocr/tesseract) OCR on the rendered page. Each
word records which of the two it came from and how confident the reading is, so you can tell
extracted text from guessed text.

## Quick start

calco needs two programs it does not ship:

- **pdfium**, the PDF engine from Chrome. `sh vendor/fetch-pdfium.sh` downloads it into
  `vendor/pdfium`, or set `$PDFIUM_LIB_DIR` to an existing copy.
- **Tesseract**, for OCR. Install it with `winget install --id UB-Mannheim.TesseractOCR -e`,
  `apt install tesseract-ocr` or `brew install tesseract`, or set `$TESSERACT` to the executable.
  `sh vendor/fetch-tessdata.sh eng` downloads the English model; pass other language codes
  (`spa`, `deu`, …) for more.

Then read a PDF:

```sh
cargo run --release --features cli -- run document.pdf --format text
```

`--format text` prints plain text; `json` (the default) and `yaml` print everything calco knows
about each page. It works on Linux, macOS and Windows.

## As a library

This is [`examples/basic.rs`](examples/basic.rs). It reads each page, runs OCR only on pages
that look like scans (almost no text, mostly covered by an image), and prints the text:

```rust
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
```

The steps are separate functions, so you can call them in whatever order you need:

- `pdf::Doc::geometry` gives a page's raw content: every character with its position and font,
  plus lines, filled shapes, images and links.
- `signals::measure` counts things about that content, such as how many characters there are or
  how much of the page an image covers. These numbers are how you decide whether a page needs OCR.
- `Tesseract::read_oriented` reads a rendered page image, turning it upright first if it was
  scanned sideways or upside down.
- `normalize::surface` groups characters into words and lines, in reading order.

## What you get

For each file, calco produces a `Document`. For each page, it holds either the page's words and
lines or the reason the page could not be read (encrypted file, corrupt page, and so on). Each
word has:

| field | meaning |
| --- | --- |
| `text`, `bbox` | the word and its rectangle on the page |
| `font`, `size`, `bold`, `italic`, `color` | how it is drawn |
| `source` | `native` (extracted from the PDF), `repaired` (extracted, with a broken font fixed) or `ocr` |
| `confidence` | 1 for native text, Tesseract's confidence for OCR |

Positions are in points (1/72 inch), measured from the top-left corner of the page as it is
displayed, so rotated pages come out the right way up.

Each page also keeps a trace: a list of what was measured and done to it, for example "the font
has no character map, so the page was read with OCR". When a page comes out wrong, the trace
says why.

The JSON Schemas for all of this are in [`schema/`](schema/).

## Deciding which pages need OCR

OCR is slow and less accurate than extracted text, so it should run only when needed. The
command-line tool decides with rules over the measured signals. These are the defaults:

```json
{
  "ocr_lang": "eng",
  "repair": false,
  "rules": [
    { "name": "scan", "when": [["glyphs", "<", 20], ["image_cover", ">", 0.5]], "then": "ocr" },
    { "name": "text_as_curves", "when": [["glyphs", "<", 20], ["strokes", ">=", 40]], "then": "ocr" },
    { "name": "no_unicode", "when": [["glyphs", ">=", 20], ["unmapped_ratio", ">", 0.1]], "then": "ocr_replace" }
  ]
}
```

They read: a page with fewer than 20 characters that is mostly an image is a scan; a page with
fewer than 20 characters and many drawn lines has its text drawn as shapes; a page where more
than 10 % of the characters cannot be mapped to real letters has text that would copy as
garbage. The first rule that matches decides what happens to the page:

| action | effect |
| --- | --- |
| `keep` | use the extracted text as is |
| `ocr` | add OCR text to the page |
| `ocr_replace` | throw away the extracted text and use OCR instead |
| `quarantine` | do not read the page; report it as quarantined |

A page that matches no rule is kept. Some of the signals rules can use:

| signal | meaning |
| --- | --- |
| `glyphs` | characters on the page |
| `image_cover` | fraction of the page covered by images, 0 to 1 |
| `strokes` | drawn lines and thin rectangles |
| `unmapped_ratio` | fraction of characters with no known Unicode value |
| `words`, `symbol_ratio`, `letter_ratio` | words, and the fraction made of symbols or of letters |
| `lexicon_words`, `lexicon_ratio` | with a `lexicon` file (one word per line), how many words it contains and the fraction found in it |

`signals::Signals::to_map` lists them all. `ocr_lang` is the Tesseract language, and
`"repair": true` tries to fix broken fonts using the lexicon before falling back to OCR. Save
your own rules to a file and pass it with `--policy rules.json`.

## Features

The library is split into Cargo features, so you only build what you use:

| feature | what it adds |
| --- | --- |
| *(always)* | the output types, word and line grouping, signals |
| `pdf` | reading PDFs with pdfium, plus font repair, links and signed-PDF revisions |
| `tesseract` | OCR |
| `zip` | reading files inside zip archives |
| `helpers` | running pages in parallel |
| `policy` | the JSON rules above |
| `cli` | the `calco` command-line tool |

`pdf`, `tesseract` and `helpers` are on by default. With `--no-default-features` nothing external
is needed.

pdfium cannot render the same document from several threads at once, so `pdf::Doc` serializes
access to it and only OCR runs in parallel.

## Other commands

The `calco` binary has a few tools beyond `run`:

- `calco explain <pdf> --page N --out dir/` prints everything about one page (signals, the rule
  that matched, the trace, timings) and saves an image with each word colored by source.
- `calco bench` checks whether a change made reading worse. `bench synth` generates PDFs whose
  correct text is known, `bench run` reads a set and saves a report, and `bench compare` fails if
  any page got worse between two reports.
- `calco serve --workers K` starts an HTTP server that reads uploaded documents, with a web viewer
  at `/` that shows each page's image, words and trace.

`--events file.jsonl` on `run` writes how long each step took, one line per step.

## Contributing

[`CLAUDE.md`](CLAUDE.md) has the rules for humans and agents alike: the checks a pull request
must pass and the files that must not be edited by hand.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

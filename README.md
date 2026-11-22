# instant-layer

Una caja de herramientas para llevar cualquier documento a glifos confiables: extraer la
geometría de un PDF, medir señales baratas, reparar fuentes rotas, leer con OCR y normalizar
en palabras y líneas. Cada herramienta hace una cosa y devuelve lo que hizo, pero ninguna
decide qué camino toma una página. Esa decisión es la **política**, y la escribe quien usa la
librería, porque depende de su corpus: los umbrales calibrados con balances de la CNV no
sirven para contratos en inglés.

Por eso la librería se usa como sqlx y no como un ORM: el flujo llama a las funciones en el
orden que quiere y deja escrito en la traza qué midió y qué decidió.

```rust
let pdfium = pdf::Pdfium::load()?;
let doc = pdf::Doc::open(&pdfium, &bytes)?;
for i in 0..doc.pages() {
    let mut g = doc.geometry(i)?;
    let s = signals::measure(&g);
    if s.glyphs < 20 && s.image_cover > 0.5 {
        let read = ocr.read_oriented(&doc.render(i, ocr.dpi())?)?;
        tesseract::apply(&mut g, read.words, tesseract::Mode::Add);
    }
    let normal = normalize::surface(&g);
}
```

## El pack

Es un solo crate con features, como bajar un pack en vez de una dependencia suelta:

| feature | qué trae |
| --- | --- |
| *(siempre)* | `ir` (los contratos), `normalize`, `signals`, `lexicon`, `image`, `sniff` |
| `pdf` | pdfium (geometría y render) y lopdf (`ToUnicode`, vínculos, revisiones); `pdf::gid` repara índices de glifo en orden Mac |
| `tesseract` | OCR como proceso externo, con la orientación resuelta y los artefactos conocidos limpios |
| `zip` | las entradas de un zip, sin desarmar paquetes de documento (docx, epub) |
| `helpers` | `par_map` con estado por hilo y `pdf_pages` (extracción en serie, el resto en paralelo) |
| `cli` | política declarativa en JSON (`rules`) y el binario `instant-layer` |

Por defecto vienen `pdf`, `tesseract` y `helpers`. Con `--no-default-features` queda solo lo
que no depende de ningún motor.

## Contratos

`ir::Document` (v2) tiene la información declarada del archivo y, por cada superficie, un
resultado y la traza que llevó a él. El resultado es `drawn`, con la superficie normalizada, o
`missing`, con un motivo tipado. La traza es una lista de `Step` que tienen todos la misma
forma (quién, si aceptó, qué midió y una nota), y es la herramienta de depuración: "página 4,
`unmapped_ratio` 0,12, regla `sin unicode` → OCR que reemplaza".

Cada glifo y cada palabra dicen de dónde salieron (`native`, `repaired` u `ocr`) y con qué
confianza (1 para lo nativo). No hay campos opcionales ni `null`, de modo que quien consume
no tiene que bifurcar. Los esquemas están en [`schema/`](schema/), y
`UPDATE_SCHEMAS=1 cargo test` los regenera.

Las coordenadas van en puntos, en el espacio de visualización: la página como se ve, con
`/Rotate` aplicado y el origen arriba a la izquierda de la CropBox.

## La política

Hay dos maneras de escribirla. La completa es un flujo en Rust con las herramientas, como
[`examples/cnv`](examples/cnv/main.rs), que reúne todo lo que antes estaba cableado en el
engine: los umbrales del corpus CNV, su léxico, qué versión de un PDF firmado se lee y el
arreglo de importes leídos por OCR. La otra es declarativa: reglas en JSON sobre las señales,
para el binario. [`examples/cnv/policy.json`](examples/cnv/policy.json) expresa el mismo ruteo
y, sobre las tres muestras de la comparación, da el mismo texto que el flujo en Rust y que el
engine anterior.

```sh
sh vendor/fetch-pdfium.sh
sh vendor/fetch-tessdata.sh
cargo test --all-features
cargo run --release --example cnv -- salida/ ../cnv/corpus/30538748478/*.pdf
cargo run --release --features cli -- run <ruta> --policy examples/cnv/policy.json --format text
```

Tesseract se instala aparte (`winget install --id UB-Mannheim.TesseractOCR -e`, o `$TESSERACT`
con la ruta al ejecutable). pdfium se busca en `vendor/pdfium/bin` o en `$PDFIUM_LIB_DIR`.

## Concurrencia

pdfium tiene estado global y se corrompe si varias copias del mismo PDF se renderizan
intercaladas ([`docs/experimentos/pdfium-espurio.md`](docs/experimentos/pdfium-espurio.md)).
Por eso `pdf::Doc` abre el documento una sola vez detrás de un lock, y lo único que corre en
paralelo es lo que viene después, como el OCR. El modelo `tessdata_best` satura los núcleos
físicos, así que `helpers::default_jobs` usa la mitad de los lógicos.

## Medir, depurar y servir

Los tiempos no entran al `Document`, porque el `Document` tiene que dar lo mismo en cada
corrida. Viajan aparte, como eventos (`events::Event`: documento, superficie, etapa, ms), hacia
el `Sink` que elija quien llama: descartarlos, juntarlos en memoria o escribirlos como JSONL
con `--events`.

`instant-layer bench` responde dos preguntas: si la lectura empeoró y cuánto cuesta leer.

```sh
instant-layer bench synth bench/sintetico            # PDFs generados con su verdad
instant-layer bench run bench/sintetico --policy examples/cnv/policy.json --out base.json
instant-layer bench run ../cnv/bench/cnv-fijo.txt --policy examples/cnv/policy.json --out fijo.json
instant-layer bench compare base.json nuevo.json     # falla si algo empeoró
instant-layer bench sample ../cnv/corpus --n 15 --exclude ../cnv/bench/cnv-fijo.txt --out fresca.txt
instant-layer bench scaling ../cnv/bench/cnv-fijo.txt --policy examples/cnv/policy.json --threads 1,2,4 --procs 1,2,4
instant-layer bench model fijo.json --scaling scaling.json --out modelo.json
```

El conjunto sintético tiene la verdad, así que mide error por carácter e importes encontrados.
El conjunto fijo (`../cnv/bench/cnv-fijo.txt`, 15 PDFs del corpus real) no tiene verdad, pero sirve
para la regresión: cada página guarda su ruta y un hash de su texto, y `compare` dice qué
páginas cambiaron y si mejoraron o empeoraron por léxico, importes y páginas perdidas. El
modelo de capacidad parte del costo por página de cada ruta y de la curva de escalado, y da
páginas por hora para lotes (según núcleos y la mezcla de OCR) y latencia p50/p95 para pedidos
interactivos (según la cantidad de workers). Lo que se mide sobre un corpus (sus manifiestos,
sus corridas de referencia, las imágenes de `explain`) vive con el corpus, en `../cnv/bench`, y
acá queda solo el código. Lo que se aprendió está en [`docs/benchmark.md`](docs/benchmark.md).

Para depurar una página, `instant-layer explain <pdf> --page N --out dir/` devuelve un JSON
con la ruta, la regla, las señales, la traza y los tiempos, y escribe un PNG con cada palabra
pintada según de dónde salió: azul lo nativo, violeta lo reparado, verde el OCR y rojo el OCR
dudoso. Está pensado para que un agente lo lea y para que una persona lo mire.

`instant-layer serve --workers K` levanta un servidor con K procesos worker (uno por núcleo
físico, porque pdfium no escala con hilos). Tiene dos colas: la interactiva, que siempre pasa
primero y devuelve las páginas a medida que salen (`POST /api/docs`, como eventos SSE), con la
primera página de cada pedido adelante de todo; y la de lotes, que reparte en ronda entre
trabajos (`POST /api/batch`). En `/` hay un visor que muestra cada
página con su ruta, su imagen anotada, su traza y un laboratorio de política: se edita el JSON
de reglas y se ve qué páginas cambiarían de ruta, usando las señales ya medidas y sin volver a
leer nada. `instant-layer lab <reporte.json> --policy otra.json` hace lo mismo en la terminal.
`instant-layer loadtest` manda pedidos concurrentes al servidor y, con `--report` y
`--scaling`, predice cuánto tendría que tardar esa carga: con 4 workers acertó a menos del 1 %.

## Historia

Hasta el 2026-11-22 esto era un workspace de crates con router, store por contenido, linaje y
adaptadores que decidían solos qué hacer con cada página. Esa versión, con los experimentos del
crate `lab` que citan los documentos de [`docs/experimentos`](docs/experimentos/README.md),
quedó en el tag `pre-rework`. [`docs/inventario-decisiones.md`](docs/inventario-decisiones.md)
explica qué decisiones se separaron y por qué.

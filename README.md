# instant-layer

Backend de documentos: recibe blobs y entrega, por cada documento, sus glifos normalizados en
palabras y líneas, superficie por superficie. Cada formato entra por un adaptador (hoy PDF y
zip); lo que valida el diseño está en [`spike/`](spike/README.md).

El frontend (Layout, outline, docx, Pandoc y el contrato `ir::Document`) se archivó el
2026-11-20 en `../instant-layer-front` (tag `archivado-2026-11-20`). Acá queda solo el
backend: llevar cualquier PDF a una salida de glifos normalizada y estable.

## Workspace

Un solo binario y cada pieza como crate de librería. El núcleo (`router`) no conoce ninguna
tecnología: habla con el trait `Adapter` de `broker` (un formato → backend, o blobs
anidados). El binario arma el registro y normaliza.

```text
crates/
├── engine/       el binario: CLI + pipeline
├── ir/           contratos (backend crudo y normalizado, versionados), mensajes, Hash
├── broker/       trait Adapter; Ctx con el pool de hilos y los blobs
├── store/        blob store por contenido, linaje y cuarentena en disco
├── router/       identifica cada blob por sus bytes y se lo pasa al adaptador que lo reclama
├── adapter-pdf/  pdfium: revisiones incrementales, geometría por página, pasadas (OCR)
├── adapter-zip/  cada archivo vuelve al router
└── normalize/    geometría cruda → palabras y líneas, con el formato resuelto por palabra
schema/           JSON Schema de cada contrato, generado desde `ir` y verificado por sus tests
spike/            código descartable (pdfium, censo, Tagged PDF); fuera del workspace
```

## Uso

Los binarios y modelos de terceros no se versionan. `vendor/fetch-pdfium.sh` baja pdfium
(o se apunta `$PDFIUM_LIB_DIR` a otra carpeta) y `vendor/fetch-tessdata.sh` el modelo de OCR
en castellano (`tessdata_best`). Tesseract se instala aparte
(`winget install --id UB-Mannheim.TesseractOCR -e`, o `$TESSERACT` con la ruta al ejecutable);
sin él, el pipeline corre igual y las páginas escaneadas van a cuarentena.

```sh
sh vendor/fetch-pdfium.sh
sh vendor/fetch-tessdata.sh
cargo test
cargo run --release -- run ../cnv-etl/pdfs/30538748478   # un back.ready por línea
cargo run --release -- --format yaml run <ruta>           # los documentos normalizados enteros
cargo run -- show <hash>                                  # un Normalized ya guardado
cargo run -- text <hash>                                  # su texto, renglón por renglón
cargo run --release -- --jobs 4 run <ruta>                # hilos del Ctx
cargo run -- lineage <hash>                               # de dónde salió un blob
cargo run --release -- --dry-run run <ruta>               # con un store temporal
```

## Contratos

El engine entrega un `back.ready` por documento, sin páginas en el contrato. Hay dos
niveles del mismo backend: el **crudo** (`ir::Back` con un `SurfaceGeometry` por superficie,
tal como lo dio el adaptador, después de sus pasadas) y el **normalizado** (`ir::Normalized`
con un `NormalSurface` por superficie): líneas con su ángulo y baseline, palabras con
familia, tamaño, negrita, cursiva, color, y si salieron de OCR con su confianza. Las rayas,
rellenos, imágenes y vínculos pasan tal cual. La normalización descarta el texto invisible
huérfano (capas de OCR que no están sobre una imagen), la negrita falsa (el mismo glifo
dibujado dos veces) y las barras que Tesseract lee de los bordes de tabla; no arma bloques,
tablas ni títulos. Los esquemas están en [`schema/`](schema/); `UPDATE_SCHEMAS=1 cargo test
-p ir` los regenera.

## IR geométrica (v1)

Coordenadas en puntos, en el espacio de visualización: la página como se ve, con `/Rotate`
aplicado y el origen arriba a la izquierda de la CropBox. Glifos con ángulo (horario, 0 =
lectura normal), trazos finos con color, rectángulos de relleno (sin fondos de página) e
imágenes. Una palabra de OCR entra como un glifo con la palabra entera y su confianza.
Agregar campos opcionales no rompe; cambiar el significado de uno obliga a subir `IR_VERSION`.
Un test procesa dos veces el mismo PDF en stores separados y exige los mismos hashes, y el
linaje de cada extracción registra la versión de pdfium.

## Adaptadores sobre el corpus CNV

Sobre 1.031 archivos (515 `.pdf` y 516 `.json`), en 12 segundos en release: 491 PDFs únicos
(22 están repetidos en varias presentaciones), 199 con actualizaciones incrementales cuyo
original se corta y se reinyecta (los 199 abren en pdfium), 2 `.docx` subidos como PDF (sin adaptador desde el corte: `unrecognized`) y los `.json` como `unrecognized` (ningún
adaptador los reclama). La detección de
revisiones coincide archivo por archivo con el censo del spike, descontando los linealizados.

De un PDF con actualizaciones se procesa el original; el archivo completo solo sigue si sus
revisiones cambiaron la cantidad de páginas (una firma no las cambia). En el corpus eso pasa
en 2 PDFs, así que salen 493 backends. 37 de los PDFs traen marcadores.

## Cobertura de patrones

| Patrón | Cobertura |
| --- | --- |
| `no_text_layer` | pasada `ocr` (Tesseract, `spa`, 300 dpi, una palabra por glifo con confianza) |
| `invisible_text_over_image` | normalize: el OCR previo sobre una imagen se lee como texto |
| `loose_glyphs` | normalize: el PDF no dibuja espacios y las palabras se cortan por geometría |
| `unmapped_font` | sin cobertura: cuarentena (3 páginas en el corpus) |

## La frontera de los adaptadores

Los adaptadores no ven el store entero: ven un `Ctx`, con hilos y un store direccionado por
contenido (`broker::Blobs`: guardar con linaje, leer por hash). Lo que devuelven es un
`ir::Adapted` (un blob anidado o un backend guardado) más los casos no resueltos. Todo lo que
cruza esa frontera tiene esquema en [`schema/`](schema/), así que correr un adaptador en otro
proceso o en wasm es serializar los mismos mensajes.

## Paralelismo

El engine le presta hilos a cada adaptador y a la normalización por el `Ctx` (`par_map`, con un
estado por hilo; ver también [la frontera de los adaptadores](#la-frontera-de-los-adaptadores)). El de PDF extrae las páginas en serie, porque pdfium serializa todas sus
llamadas detrás de un mutex global, y corre las pasadas en el pool con un OCR por hilo; el
render de una página (~0,1 s) pasa por el mutex, pero Tesseract es un proceso aparte. Sobre
un escaneo de 22 páginas en 8 núcleos físicos: 64 s con 1 hilo, 17 s con 4, 15 s con 8 y
21 s con 16. El modelo `tessdata_best` es de punto flotante y satura los núcleos físicos, por
eso el valor por defecto es la mitad de los lógicos. Los hashes son idénticos con 1 y con 16
hilos.

Como los documentos pasan de a uno, la extracción de un PDF ya no se superpone con el OCR
del anterior. Sobre 15 carpetas del corpus el efecto no se distingue del ruido: el mismo
código tardó entre 54 y 91 s en corridas distintas.

## Extracción sobre el corpus CNV

493 PDFs → 21.097 páginas en 344 segundos (release, un hilo), sin páginas en cuarentena.
Patrones: 3.949 páginas sin capa de texto, 210 con glifos sueltos, 96 con OCR previo
invisible y 3 con fuente sin mapeo. La geometría cruda ocupa 585 MB comprimida (8,6 GB en
JSON plano; ~500 KB por página sin comprimir).

## Pasadas sobre el corpus CNV

21.097 páginas → 21.094 superficies dibujadas en 77 minutos con 8 hilos; las 3 restantes son
las de fuente sin mapeo, en cuarentena. El OCR corrió en las 3.949 páginas escaneadas sin
fallas: 1,5 millones de palabras (mediana de 357 por página; 3 páginas en blanco), confianza
mediana 0,96 y 7,1% por debajo de 0,6. De los 72.394 importes con formato `1.234.567`, el
10,5% tiene confianza menor a 0,8: el intérprete tiene que tratar esos valores con cuidado.

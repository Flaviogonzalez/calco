# Inventario de decisiones: mecanismo, ruteo y negocio

Notas del 2026-11-22. La idea que lo motiva es separar dos niveles. Por un lado, **cómo
resuelve una estrategia sus glifos** (decodificar índices Mac, leer con OCR, girar con OSD):
eso es conocimiento sobre cómo fallan los PDF y vive adentro de cada estrategia. Por otro,
**qué estrategia se aplica a qué página**: eso lo decide el negocio para su corpus y debería
estar declarado afuera del núcleo, no adivinado por el engine.

Para llegar ahí, se recorrió cada umbral y cada decisión fija del código y se la clasificó en
una de estas categorías:

| marca | categoría | qué hacer con ella |
| --- | --- | --- |
| **C** | criterio interno de una estrategia: "¿mi resultado sirve?" | queda adentro como constante; se expone solo cuando un segundo corpus necesita otro valor |
| **R** | ruteo: "¿esta página va por este camino?" | sale a la política del corpus |
| **N** | negocio infiltrado: qué *debería* decir el documento | sale del núcleo, a un oráculo que puntúa y no reescribe |
| **K** | recurso del corpus (léxico, idioma del OCR) | se inyecta con la política; lo usan C y R |
| **M** | mecánica: geometría, límites de seguridad, operación | no es una decisión; queda como está |

## Extracción (`adapter-pdf/src/extract.rs`, `lib.rs`)

| decisión | dónde | marca | nota |
| --- | --- | --- | --- |
| `THIN`, `LINE`, `SLACK`, `BACKGROUND`, `IMAGE_MIN`, `IMAGE_MAX` | `extract.rs:12-22` | M | geometría de rayas, rellenos e imágenes |
| descartar los espacios y saltos que inventa pdfium (`is_generated`) | `extract.rs:351` | C | la geometría se vuelve a cortar en `normalize` |
| con revisiones incrementales se procesa el original, y el completo solo si cambió la cantidad de páginas | `lib.rs:159-167` | **R** | define qué versión del documento "es la verdad"; en la CNV, las revisiones son firmas. Otro corpus puede querer la última |

## Reparación de índices de glifo (`adapter-pdf/src/gid.rs`)

| decisión | dónde | marca | nota |
| --- | --- | --- | --- |
| tablas `MAC` y `HIGH` | `gid.rs:15-35` | C | conocimiento puro sobre el orden de glifos de Mac |
| `MIN_CONTROL = 3`, `MIN_WORDS = 5`, `MIN_LEXICAL = 0.5` | `gid.rs:37-41` | C | aceptación: "¿la decodificación dio texto?" |
| el léxico con el que acepta | `gid.rs` → `measure::LEXICON` | K | son las 3000 palabras más comunes de la CNV, compiladas en el binario |
| la reparación corre siempre, al final de la extracción | `extract.rs:378` | R | hoy está prendida para todo corpus; en la política sería un paso por defecto que se puede apagar |

## Fuentes con `ToUnicode` roto (`adapter-pdf/src/fonts.rs`)

| decisión | dónde | marca | nota |
| --- | --- | --- | --- |
| `MAX_CODES` | `fonts.rs:11` | M | límite de seguridad |
| `COLLISION_RATIO = 0.25`, `MIN_CODES = 16` | `fonts.rs:15-17` | C | definen la *señal* `collided`; están calibrados (sanas ≤ 0,16, sintéticas ≥ 0,32) |
| `collided` no activa ningún patrón | `measure.rs:58-60` | **R** | es una decisión de ruteo explícita ("mandarlas a cuarentena perdería ese texto") y explica el caso B de la comparación: la página con `Compaftia` sigue nativa. Con una política, la CNV podría decir "fuente sintética → OCR de reemplazo", porque ahí los importes importan más que conservar el texto |

## Medidas y patrones (`adapter-pdf/src/measure.rs`)

Este es el centro del ruteo, y la separación ya está casi hecha. `Measures` son las señales
(mecanismo) y `Measures::patterns()` es la política, mezclada en el mismo archivo.

| decisión | dónde | marca | nota |
| --- | --- | --- | --- |
| cálculo de `glyphs`, `unmapped`, `collided`, `invisible`, `image_cover`, `strokes`, palabras y léxico | `measure.rs:68-133` | C | las señales; quedan en el núcleo |
| `MIN_TEXT = 20`, `SCAN_COVER = 0.5`, `OUTLINED_STROKES = 40`, `BLANK_SCAN_COVER = 0.25`, `BLANK_OUTLINED_STROKES = 10` → `no_text_layer` | `measure.rs:30-41`, `138-143` | **R** | |
| `invisible * 2 > glyphs` sobre escaneo → `invisible_text_over_image` | `measure.rs:144` | **R** | |
| `LOOSE_CHARS_PER_OBJECT = 1.5`, `LOOSE_MIN_CHARS = 50` → `loose_glyphs` | `measure.rs:43-44` | **R** | |
| `UNMAPPED_RATIO = 0.1` → `unmapped_font` | `measure.rs:46` | **R** | |
| `LEXICAL_MIN_WORDS = 30`, `LEXICAL_RATIO = 0.1`, `SYMBOL_*` → `garbled_text` | `measure.rs:14-27` | **R** | |
| `garbled_text` solo se evalúa si no hubo `unmapped_font` (`else if`) | `measure.rs:150` | **R** | precedencia entre reglas |
| el léxico | `measure.rs:12` | K | |
| `measure` llama a `normalize::surface` para contar palabras | `measure.rs:115` | — | **acoplamiento**: el adaptador depende de la etapa que viene después. Con la política afuera, la señal léxica podría calcularse sobre el normalizado |

## Pasadas (`adapter-pdf/src/passes/mod.rs`, `lib.rs:112-118`)

| decisión | dónde | marca | nota |
| --- | --- | --- | --- |
| `no_text_layer` → OCR que suma al texto nativo | `passes/mod.rs:79-81` | **R** | |
| `unmapped_font`, `garbled_text` → OCR de reemplazo | `lib.rs:117` | **R** | |
| `invisible_text_over_image`, `loose_glyphs` → resueltos aguas abajo | `passes/mod.rs:74-77` | **R** | |
| patrón sin cobertura → cuarentena de la página | `passes/mod.rs:121-124` | **R** | política estricta; otro corpus podría preferir dejar pasar el texto con una marca |
| sin Tesseract, los patrones de OCR quedan sin cobertura | `passes/mod.rs:79` | **R** | consecuencia de la regla anterior |

## OCR (`adapter-pdf/src/ocr.rs`, `passes/tesseract.rs`)

| decisión | dónde | marca | nota |
| --- | --- | --- | --- |
| 300 dpi, grises, `--psm 3`, un hilo por proceso | `tesseract.rs:61`, `ocr.rs:52` | C | |
| idioma `spa` | `engine/src/pipeline.rs:129` | K | fijo en el engine |
| `OSD_MIN_CONFIDENCE = 2.0`, `CREDIBLE_CHARS = 200`, `CREDIBLE_SHARE = 0.8`, confianza 0,85, candidatos de giro | `tesseract.rs:178`, `251-256` | C | la comparación del 2026-11-22 lo validó: fue el único que leyó bien la hoja girada |
| los trazos dentro de una palabra reconocida se descartan (0,5 pt de holgura) | `ocr.rs:89`, `98-100` | M | |

## Normalización (`normalize/src/lib.rs`, `words.rs`)

| decisión | dónde | marca | nota |
| --- | --- | --- | --- |
| el texto invisible que no está sobre una imagen se descarta | `words.rs:99` | **R** | política de contenido: "lo que el autor escondió no se lee". Para auditoría podría interesar justamente eso |
| ángulos a ±1° se redondean a 0 | `words.rs:103` | M | |
| `WORD_GAP`, `GAP_WORD_MIN`, `GAP_INTRA_MAX`, `GAP_JUMP_MIN` | `words.rs:7-16` | C | calibrados en la CNV, pero el mecanismo es genérico |
| unir líneas por baseline (0,3 × tamaño) o por superposición en OCR (0,5) | `words.rs:194-201` | C | |
| negrita falsa (`fake_bold`: 0,25 × tamaño, medio ancho) | `words.rs:141-144` | C | |
| negrita por nombre de fuente, o peso 600–1000 si el nombre es genérico | `words.rs:146-159` | C | |
| las `\|` de OCR se descartan como bordes de tabla | `words.rs:182` | C, **mal ubicado** | es conocimiento de cómo falla Tesseract: le corresponde a la estrategia de OCR, no a `normalize` |
| puntos guía que el OCR leyó como letras (`LEADER_NOISE`) | `lib.rs:80-104` | C, **mal ubicado** | lo mismo; además la lista de letras está ajustada al español |
| `ocr_amount`: quitar basura del borde y **cerrar el paréntesis** de un importe negativo | `lib.rs:58-78` | **N** | es lo único que inventa un glifo a partir de lo que *debería* decir un balance. Va a un oráculo de importes que marque la palabra, no que la reescriba |

## Engine

| decisión | dónde | marca | nota |
| --- | --- | --- | --- |
| hilos por defecto: la mitad de los lógicos | `engine/src/main.rs:33` | M | |

## Qué sale de esto

**La arquitectura soporta el corte.** El ruteo no está desparramado: casi todo vive en
`Measures::patterns()` y en el `Registry` de pasadas, dos lugares chicos. Las señales ya se
guardan con nombre (`Measures::to_map`) y viajan en cada `SurfaceJob`. Pasar a una política
declarada es reemplazar `patterns()` y `Registry::standard` por algo que lea reglas
"si señal, entonces estrategia", sin tocar las estrategias.

**Hay tres cosas mal ubicadas.** Las dos limpiezas de artefactos de OCR (`|` y puntos guía)
están en `normalize` y le corresponden a la estrategia de OCR. `ocr_amount` es negocio y tiene
que salir del núcleo. Además, `measure` depende de `normalize`, y eso conviene cortarlo cuando
se mueva la política.

**Los dos huecos de la comparación son de ruteo, no de estrategia.** En el caso B la señal
existe (`collided`) y la decisión de no usarla está escrita. En el caso A (pág. 4 del PDF de
subconjunto) la estrategia que la resuelve también existe (el OCR de reemplazo), pero ninguna
regla la manda ahí. Los glifos de control son solo el 5 % de la hoja, porque la mayoría de los
índices pasa de 0x20 y cae en ASCII imprimible, así que `unmapped_font` (10 %) no dispara.
Falta confirmar con las medidas guardadas por qué `garbled_text` tampoco disparó.

**Recursos de corpus fijos en el binario.** El léxico de la CNV y el idioma `spa` del OCR
deberían venir con la política, porque los usan tanto los criterios como el ruteo.

En filas de este inventario: 15 de ruteo (R), 13 de criterio interno (C, algunas agrupan
varias constantes), 1 de negocio (N), 3 de recursos de corpus (K: el léxico, que aparece dos
veces, y el idioma) y el resto mecánica.

## Cómo quedó después del rework (2026-11-22)

El corte se hizo entero y no por partes. El workspace pasó a ser un solo crate con features,
y lo que este inventario marcó terminó en estos lugares:

| marca | dónde quedó |
| --- | --- |
| **M** | en la librería, igual que antes: `pdf::extract`, `normalize`, `zip`, `helpers` |
| **C** | adentro de cada estrategia, como constante: `pdf::gid` (acepta solo si el léxico lee el resultado), `tesseract` (orientación con guarda, salteo si la lectura ya es creíble) |
| **R** | afuera: en el flujo de [`examples/cnv`](../examples/cnv/main.rs) o en una política JSON ([`examples/cnv/policy.json`](../examples/cnv/policy.json)); la librería solo da `signals` |
| **N** | `ocr_amount` se fue a `examples/cnv` como transformación del flujo sobre la salida normalizada |
| **K** | el léxico es un `Lexicon` que pasa quien llama; el de la CNV vive en `examples/cnv/lexico.txt`; el idioma del OCR es un argumento de `Tesseract::discover` |

Las tres cosas mal ubicadas se movieron. Las limpiezas de `|` y puntos guía están en
`tesseract::clean`, `ocr_amount` está en el ejemplo, y `signals` sigue usando `normalize`
para contar palabras, pero ya no es parte del ruteo: es una herramienta más.

Las revisiones incrementales (fila **R** de extracción) también salieron. La librería da
`Revisions::original` y el flujo de la CNV decide leer el original.

El ruteo de los dos huecos de la comparación no cambió. El flujo de la CNV reproduce el
anterior palabra por palabra en las tres muestras, porque primero había que separar sin
cambiar el comportamiento. Ahora `collided_glyphs` llega a la traza como medida, y cubrir el
caso B es agregar una regla en el flujo, sin tocar la librería.

# Fuentes sin mapeo: cómo lo resuelve pdf2htmlEX y qué nos sirve

Notas del 2026-10-18, a partir del código de
[pdf2htmlEX](https://github.com/pdf2htmlEX/pdf2htmlEX) (clon en `Documents/GitHub/pdf2htmlEX`,
sin historia). Es el patrón `unmapped_font` de `adapter-pdf`: hoy deja 3 páginas del corpus
en cuarentena.

## Qué hace pdf2htmlEX

La respuesta corta es que no recupera el texto: hace que la página se vea bien. Su objetivo
es la fidelidad visual, así que le alcanza con que cada glifo se dibuje en su lugar, aunque
el texto debajo no signifique nada. La lógica está en `pdf2htmlEX/src/util/unicode.cc`
(`check_unicode`, `unicode_from_font`, `map_to_private`) y en
`pdf2htmlEX/src/HTMLRenderer/font.cc` (`embed_font`, el recorrido de todos los códigos de la
fuente). Para cada código de carácter prueba tres cosas, en orden:

1. **El `ToUnicode` del PDF**, si existe y el valor es aceptable. `is_illegal_unicode`
   (`util/unicode.h`) descarta caracteres de control, diacríticos combinantes, espacios de
   ancho cero y algunos rangos que los navegadores dibujan mal.
2. **El nombre del glifo.** En las fuentes de 8 bits que no son CID (Type 1 y parecidas) lee
   el nombre del glifo (`getCharName`, por ejemplo `Aacute`) y lo traduce con la Adobe Glyph
   List (`mapNameToUnicodeText`). Es la única recuperación real que hace.
3. **El Área de Uso Privado.** Si nada funciona, manda el código a un punto privado
   (`code + 0xE600`, esquivando los rangos que Safari usa para emojis) y reescribe la fuente
   embebida con esa codificación. La página se ve perfecta, pero el texto copiado son
   caracteres privados, que es justo lo que nosotros medimos como `unmapped_font`.

Además detecta un `ToUnicode` inválido por **colisiones**: si dos códigos distintos de la
misma fuente terminan en el mismo carácter, el mapa no sirve. En modo automático
(`--tounicode 0`) lo descarta entero y vuelve a empezar solo con los nombres de glifo.

## Qué nos sirve

pdf2htmlEX puede conformarse con caracteres privados porque solo dibuja; nosotros
necesitamos el texto. Por eso de su enfoque tomamos la detección y una recuperación barata,
y para el resto usamos el OCR, que ya tenemos.

- **Detectar por colisiones.** Es lo más valioso, y mejora la detección, no la recuperación.
  Hoy `measure` marca `unmapped_font` solo cuando aparecen caracteres privados. Una fuente
  cuyo `ToUnicode` manda todo a letras válidas pero equivocadas (todo a "a", todo a
  espacios) pasa sin aviso, y su texto entra al documento como bueno. Contar colisiones por
  fuente lo detectaría. La dificultad: pdfium nos da el texto de cada glifo pero no el código
  de carácter original, así que hay que ver si `pdfium-render` expone el código o el índice
  del glifo en la fuente.
- **Nombres de glifo.** Es una recuperación barata, pero pdfium no los da directo. Habría que
  leer el `/Encoding /Differences` del diccionario de la fuente, o los nombres del programa de
  fuente embebido (`FPDFFont_GetFontData` más un parser como `ttf-parser`). Sirve en las Type 1
  con nombres estándar; no en las fuentes con subconjunto y nombres inventados (`g123`).
- **OCR como respaldo.** Cuando no hay nada que recuperar, la pasada de OCR resuelve:
  renderizar la página, reconocerla y descartar los glifos privados. Cubrir `unmapped_font`
  así es un cambio chico en el registro de pasadas (`adapter_pdf::passes::Registry::standard`) y saca de
  cuarentena las 3 páginas del corpus sin tocar fuentes.

## Orden propuesto

1. Cubrir `unmapped_font` con OCR: lo inmediato, y vacía la cuarentena del corpus.
2. Medir colisiones en `measure`: revela casos que hoy pasan sin aviso.
3. Nombres de glifo, solo si después de lo anterior siguen quedando casos.

## Colisiones: implementado (2026-10-18)

pdfium no expone el código de carácter de un glifo en ninguna función de su API C
(`fpdf_text.h` y `fpdf_edit.h` solo dan el Unicode ya mapeado), así que forkear
`pdfium-render` no lo resolvía. El `ToUnicode` de cada fuente se lee con lopdf
(`adapter-pdf/src/fonts.rs`): para medir colisiones alcanza con el mapa, sin saber qué glifo
de la página corresponde a qué código. Una fuente colisiona si tiene al menos 16 códigos que
van a un carácter visible y al menos un 25% de esos comparte el carácter con otro código
(los espacios no cuentan).

Sobre el corpus entero (3.653 fuentes con `ToUnicode` en 362 PDFs, 22 s con lopdf), 3.619
no tienen ninguna colisión. Las sanas que sí tienen llegan a 0,16: variantes de glifo en
Cambria y mapas identidad de 65.511 códigos (0,03). Las que pasan el umbral (de 0,32 a 0,78)
no son mapas rotos, sino **fuentes sintéticas de un OCR anterior** (`*Tahoma-Bold-12356`,
`*Verdana-10212`): el software que generó el PDF creó un glifo por cada forma que vio, y por
eso varios códigos van a la misma letra. El texto se lee, pero con los errores de ese OCR, y
justo en los importes: `2l.802.7S3`, `3.769.SOS`, `duraci6n`. Son 2 páginas en todo el
corpus (`30707002294` p. 50 y `30714348007` p. 27). Hay más fuentes de este tipo que no
colisionan y no se detectan (`*Microsoft Sans Serif-10213`, con `Aut6noma`).

El nombre de fuente de cada glifo de pdfium no coincide siempre con el `BaseFont`. A veces
pdfium quita el prefijo del subconjunto (`YBLCMP+Cambria,Bold` → `Cambria,Bold`) y la
codificación de una Type0 (`-Identity-H`). Por eso los nombres se comparan sin las dos cosas,
y un nombre cuenta como roto solo si todas las fuentes que lo llevan colisionan.

`measure` cuenta esos glifos en `collided`, que viaja en las medidas de cada página, pero
todavía no activa un patrón. Un patrón sin pasada manda la página a cuarentena, y eso
perdería texto que se lee. La cobertura que corresponde es un OCR que reemplace los glifos
de esas fuentes. `cargo run --release -p adapter-pdf --example collisions -- <ruta> -v`
recalcula todo esto.

Los nombres de glifo siguen sin implementar.

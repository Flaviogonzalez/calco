# Spike: pdfium → IR geométrica → tabla

Código descartable para validar tres supuestos del diseño antes de armar el workspace:
que pdfium expone lo que necesita la IR, que el layout por reglas resuelve una tabla real
(Polledo, página 4) y qué patrones tiene el corpus.

## Correr

```sh
sh vendor/fetch-pdfium.sh          # baja pdfium.dll a vendor/pdfium (no se versiona)
cargo build --release

P=../../cnv-etl/pdfs/30538748478/2026-06-30_a238f75b-8ae4-4c48-6cda-83adb6d1d515.pdf
cargo run -- pages "$P"            # título de cada página
cargo run -- dump "$P" 4 lines     # glifos → palabras → líneas
cargo run -- dump "$P" 4           # tabla detectada (+ out/ir-p4.json, out/table-p4.json)
cargo run -- tags "$P"             # tipos del árbol Tagged PDF
cargo run --release -- census ../../cnv-etl/pdfs   # out/census-*.jsonl
python analyze.py                  # resumen del censo
```

## Módulos

- `ir.rs`: IR v0 (glifos con bbox, baseline, fuente, peso, modo de render, objeto de texto; trazos finos; imágenes).
- `lines.rs`: palabras por hueco entre glifos (umbral fijo 0.2 × tamaño) y líneas por baseline.
- `table.rs`: columnas por borde derecho de números, región, cabecera, etiquetas partidas, sangría y rayas.
- `ops.rs`: conteo de `Tj`/`TJ` con lopdf y recorrido del árbol de estructura.
- `census.rs`: medidas por PDF y por página.

## Hallazgos (1/10/2026, corpus CNV de 510 PDFs / 22.370 páginas)

**pdfium alcanza para la IR.** Da glifos con bbox, baseline, fuente, peso, modo de render y
color, y marca los espacios que inventa (`is_generated`). Crea un objeto de texto por operador
`Tj`/`TJ`: coincide con lopdf en 21 de 22 páginas de muestra (una por generador); la excepción
(iLovePDF) cuenta de más en pdfium, presumiblemente por texto dentro de form XObjects. No hace
falta un segundo parser para medir patrones. lopdf queda para lo que el wrapper no expone: el
árbol de Tagged PDF y, más adelante, el corte por revisiones.

**Layout por reglas resuelve Polledo p4** tal como el árbol objetivo del diseño: etiqueta en dos
líneas unida, columna de notas, cabecera con fechas, negrita, sangría y rayas. Word dibuja los
bordes de celda como rectángulos rellenos finos, partidos por celda y pegados a la baseline de
la fila de arriba; por eso la raya se modela como separador entre filas, no como "arriba" o
"abajo" de una. Fallas conocidas: cabeceras con celdas que abarcan varias columnas (p2, p5),
etiqueta y cabecera en la misma línea (p2), sangría francesa en etiquetas partidas (p6),
niveles de sangría por umbral fijo.

**Tagged PDF sirve de referencia, normalizado.** Polledo trae 22 `Table` con `TR`/`TD`/`TH`, pero
la grilla de Word incluye columnas espaciadoras y filas vacías (p4: 30×5 contra 26×4 detectadas).
Hay que quitarlas antes de comparar. Etiquetados: 95 de 510 (Word 30 de 36, iLovePDF 36 de 95).

**Censo:**
- Sin capa de texto: 4.447 páginas (20%) en 132 PDFs (26%); 94 de esos están escaneados enteros.
  OCR es el patrón dominante, no un caso borde.
- Glifos sueltos: 208 páginas en 17 PDFs. Fuente sin mapeo (U+FFFD/PUA): 3 páginas, aunque esta
  medida no detecta un `ToUnicode` que mapea a letras equivocadas.
- Revisiones incrementales reales: 203 (40%); 84 PDFs están linealizados y traen 2 `%%EOF` sin
  revisiones, así que contar `%%EOF` sobreestima. Con firma: 197.
- Producer legible vía pdfium en 485 de 508: la metadata comprimida deja de ser un problema.
  iText (168) es la capa de firma; el generador real está debajo.
- 2 PDFs no abren en pdfium (`FormatError`): primeros candidatos a cuarentena.

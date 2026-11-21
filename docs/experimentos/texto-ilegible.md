# Texto nativo ilegible: OCR de reemplazo y patrón `garbled_text`

Rama `exp/ocr-fuentes`, sobre `exp/integrado` (con el salteo del OSD).

## El problema

En las 40 carpetas nuevas del corpus (1.096 PDFs, 51.471 hojas) aparecieron dos clases de hojas
nativas cuyo texto no sirve, aunque pdfium lo entrega sin quejarse.

La primera ya la detectaba `unmapped_font`, porque los glifos salen como `U+FFFD` o del área de uso
privado. Sin embargo, ninguna pasada la atendía, por eso 449 hojas de 8 documentos terminaban en
cuarentena como `pattern_without_pass`. El OCR normal tampoco servía, porque *agrega* lectura a lo
que ya hay y deja la basura nativa en su lugar.

La segunda no la veía nadie. Son fuentes con el `ToUnicode` corrido, que devuelven caracteres
válidos pero sin sentido. Algunas dan letras ("dozplctnlcwnctnlc") y otras dan símbolos ("i&j
0c#q 33i"). Como cada glifo tiene un carácter Unicode legítimo, `unmapped_font` no dispara.

## Qué cambia

`PdfOcr::replacing` es la misma pasada de OCR, pero vacía los glifos nativos antes de poner los
del OCR, y se registra bajo los patrones `unmapped_font` y `garbled_text`. Se llama
`ocr-reemplazo` para distinguirla en las cuentas.

`garbled_text` es un patrón nuevo de `measure.rs`. Es la única medida que entiende el idioma, y
mira dos caras de la misma basura:

- **Letras fuera del léxico**: con al menos 30 palabras de tres letras o más, si menos del 10 %
  está en el léxico, la hoja es basura. El léxico (`crates/adapter-pdf/data/lexico.txt`) son
  las 3.000 palabras presentes en más documentos de las 40 carpetas; pesa 25 KB y va dentro del
  binario con `include_str!`.
- **Símbolos**: con al menos 50 palabras, si la mitad no tiene letra ni dígito y menos del 10 %
  tiene letras, la hoja es basura. Esta cara existe porque palabras como `i&j` no llegan a tres
  letras, entonces el léxico no las cuenta.

Las palabras salen de `normalize::surface`, igual que en la salida, y solo se arman si la hoja
tiene al menos 90 glifos visibles.

## Calibración

El léxico se armó con `lab/examples/ilegible.rs` sobre las 40 carpetas. Sobre las hojas nativas
con al menos 30 palabras con letras, la proporción de palabras en el léxico se separa en dos
grupos: 150 hojas por debajo del 10 % y **ninguna entre 10 % y 20 %**. Medido sobre las 15
carpetas de la prueba anterior, que no aportaron al léxico, ninguna hoja baja del 10 % y la hoja
legible más baja tiene 17,9 % (un directorio lleno de nombres propios).

Para la cara de símbolos, la misma sonda cuenta por hoja la fracción de palabras sin letra ni
dígito. En las 15 carpetas de control, las hojas legítimas llegan hasta 50–60 % (tablas de notas
llenas de `$` y `-`). Esas hojas, sin embargo, conservan más del 17 % de palabras con letras,
mientras que la basura tiene 0–10 %:

| fracción con letras, entre hojas con ≥ 30 % de símbolos | 15 carpetas (control) | 12 docs ilegibles |
| --- | ---: | ---: |
| 0–10 % | 0 | 266 |
| 10–20 % | 1 | 17 |
| 20–30 % | 12 | 12 |
| 30–50 % | 151 | 5 |

## Resultados

En los 12 documentos con hojas ilegibles (los 8 con `unmapped_font` y 4 más con texto corrido):

| corrida | hojas sin dibujar | `ocr-reemplazo` | palabras | tiempo |
| --- | ---: | ---: | ---: | ---: |
| integrado | 449 | 0 | 163.766 | 104 s |
| + reemplazo + léxico | 0 | 599 | 385.071 | 665 s |
| + cara de símbolos | 0 | 865 | 364.371 | 915 s |

Con el reemplazo y el léxico ya no queda ninguna hoja con letras fuera del léxico, pero quedaban
283 hojas de símbolos. La segunda cara reemplaza 266 hojas más, y el documento que antes era
`&'() **(*` ahora se lee ("ESTADO DE SITUACION FINANCIERA SEPARADO… Cifras expresadas en miles
de pesos"). Las palabras bajan porque cada token de basura contaba como palabra. Quedan 17 hojas
de símbolos con entre 10 % y 20 % de palabras con letras que no se atrapan; bajar el umbral
las tomaría, pero la hoja legítima más baja del control está en 17,8 %, así que no hay margen.

En las 15 carpetas de control (18.529 hojas), el reemplazo y el léxico dejan la salida idéntica
byte a byte a la de integrado: `garbled_text` no disparó en ninguna hoja, y el tiempo fue 4.324 s
contra 4.396 s, es decir, armar las palabras dentro de `measure` no cuesta nada visible. Con la
cara de símbolos pasa lo mismo: salida idéntica, ningún disparo, 4.293 s.

## Conclusión

Funciona. Las 449 hojas que iban a cuarentena y 416 hojas nativas de basura que nadie veía
pasan a leerse con OCR, y en 18.529 hojas que no aportaron a la calibración no cambia ni un
byte ni el tiempo. Recomiendo mergearla en `exp/integrado`.

El costo es un léxico de idioma dentro del adaptador. Es español del corpus CNV; con otro corpus
habría que regenerarlo (`DUMP_LEX` en la sonda), y la cara de símbolos, que no depende del
idioma, seguiría funcionando. El tiempo extra solo lo pagan los documentos afectados, porque el
OCR de reemplazo corre únicamente sobre las hojas que disparan.

# Índices de glifo en lugar de caracteres

Rama `exp/glifos-mac`, sobre `exp/integrado`. **Funciona: decodifica sin OCR una clase de
fuentes rotas que pasaba como texto nativo, y manda al OCR la otra clase, que no tiene arreglo.**

## Cómo apareció

La corrida de 80 carpetas (1.908 documentos, 113.010 superficies) no tuvo cuarentenas de glifos,
pero la sonda `ilegible` mostró 25 hojas nativas con léxico entre 10 % y 20 %: el umbral de
`garbled_text` es 10 %, así que se escapaban. Pasadas a minúscula parecían corridas en 3
(`pdu]r` por `marzo`, `%dqfr` por `Banco`), pero mirando las palabras crudas de
la hoja el corrimiento real es de 29. El espacio sale como
U+0003, los dígitos como U+0013…U+001C y la `p` como `S`, de modo que `SDUD` es `para`. El "+3"
era una ilusión de la minúscula, que suma 32.

## La causa

Son fuentes TrueType sin `ToUnicode` cuyo código es el índice del glifo. pdfium entrega ese
índice como si fuera el carácter. Si la fuente ordena sus glifos según el orden estándar de Mac
(el de la tabla `post` formato 1), el índice 3 es el espacio, del 4 al 97 sigue ASCII corrido
en 29, y del 98 al 126 vienen las letras acentuadas: `i` = á, `p` = é, `t` = í, `x` = ñ,
`y` = ó, `~` = ú. Las tildes se confirmaron en el texto (`DxR` = año, `UpJLPHQ` = régimen).

Como el espacio sale como U+0003, que no es blanco, `normalize` tampoco corta las palabras: una
línea entera queda como una sola palabra. Por eso el léxico apenas la ve, y una hoja con títulos
sanos (en otra fuente) sube del 10 %.

Hay una segunda clase: fuentes de subconjunto que numeran sus glifos en orden de aparición
(`!"#$%`, `\u{0}\u{1}\u{2}…`). Para esas no hay tabla y solo el OCR las recupera.

## Cuántas hay

`desplazado.rs` busca hojas nativas con glifos de control (nunca legítimos), las decodifica con
la tabla Mac y mide cuánto cae en el léxico:

| corrida | hojas nativas | con glifos de control | documentos | decodificables (léxico ≥ 0,5) | otro orden (léxico < 0,5) | pocas palabras |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 80 carpetas | 97.634 | 168 | 28 | 115 (20.959 palabras) | 0 | 53 |
| 40 carpetas | 40.727 | 681 | 75 | 83 (2.858 palabras) | 127 (3.034) | 471 |
| 15 carpetas | 15.052 | 5 | 4 | 0 | 0 | 5 |

En las 80 carpetas, de las palabras decodificadas el 86,5 % está en el léxico. (La tabla cuenta ya sin U+0002, ver más abajo; las 40 y las 15 carpetas son de la primera medición, que lo incluía.) Las hojas "de
pocas palabras" casi siempre son un título o una cifra en una fuente rota dentro de una hoja
sana, y quedan como estaban.

## El arreglo

`adapter-pdf/src/gid.rs` corre al final de la extracción. Por cada fuente de la página que
tenga al menos 3 glifos de control, decodifica su texto con la tabla Mac y lo acepta si da al
menos 5 palabras con letras y la mitad está en el léxico. Lo que queda con caracteres de control
cuenta ahora como `unmapped` en `measure`, así que una hoja donde superen el 10 % de los glifos
va a `unmapped_font` y al OCR de reemplazo. Los tests son `mac_ordered_glyph_indices_decode`,
`glyphs_numbered_in_order_of_use_stay` y `a_healthy_font_is_left_alone`.

## Resultado

Sobre los 9 documentos con más hojas afectadas que se pudieron ubicar (los otros 3 vienen dentro
de zips):

| documento | clase | pasadas por OCR antes | pasadas por OCR ahora |
| --- | --- | ---: | ---: |
| 122057f5… (banco, separados) | Mac | 10 de 71 | 0 de 71 |
| 12208be3… (banco, consolidados) | Mac | 11 de 70 | 0 de 70 |
| 7 documentos de subconjunto secuencial | otro orden | 0 | todas (597) |

Los dos documentos del banco ya no pasan por el OCR: antes se reemplazaban solo sus 10 u 11
hojas peores y el resto salía corrido. Las 139 hojas nativas que quedan en los 9 documentos
tienen todas más del 60 % de léxico (medido con el léxico de 3.000 palabras del engine, donde lo
normal ronda 80–90 %). En los otros 7, que antes dejaban pasar basura en todas sus hojas, ahora
hay texto de OCR.

## Impacto en las corridas anteriores

`lab/examples/gid_residuo.rs` aplica la reparación y `measure` a la geometría cruda guardada,
sin repetir el OCR, y cuenta a qué patrón pasan las hojas que la corrida dejó nativas:

| corrida | decodificadas, siguen nativas | sin decodificar → `unmapped_font` | sin decodificar, siguen nativas |
| --- | ---: | ---: | ---: |
| 80 carpetas | 115 | 5 | 1.851 |
| 40 carpetas | 116 | 512 | 835 |
| 15 carpetas | 0 | 0 | 144 |

En las 80 carpetas el costo de OCR extra es de 5 hojas. En las 40 son 512, y son las hojas de
subconjunto secuencial: texto hecho solo de códigos de control, que antes salía como basura
nativa. Las que siguen nativas con algún glifo de control los tienen por debajo del 10 % de la
hoja (un Wingdings, un símbolo suelto).

Una primera versión contaba también U+0002, pero esa es la marca con la que pdfium señala el
guion de fin de línea y aparece en fuentes sanas (ArialMT, Verdana). Ahora se excluye. Repetida
la medición, los números no cambiaron, porque el umbral del 10 % ya las dejaba afuera.

## Límites

- Los índices altos no siguen la lista publicada: hasta el 158 coinciden, y desde ahí las
  fuentes del corpus van una posición antes (`±` por `–`, `Ë` por `Í`). La tabla `HIGH` de
  `gid.rs` lleva los confirmados con texto (ü ° • º – “ ” Í Ó, relevados con
  `lab/examples/glifos_altos.rs`) y cinco inferidos de la misma lista corrida (— ‘ ’ Á Ú). En los
  dos documentos del banco no queda ningún carácter alto sin decodificar.
- La prueba es por fuente y por página. Una fuente Mac con menos de 5 palabras en la hoja (una
  cifra suelta) no se decodifica, y sus glifos de control quedan; si superan el 10 % de la hoja,
  la hoja va al OCR.

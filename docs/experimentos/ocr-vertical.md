# OCR de hojas giradas: Tesseract lee los renglones verticales solo

2026-11-22. El benchmark sintético lo encontró en su primera corrida.

## Qué pasaba

El caso `escaneo-girado` del conjunto sintético es un escaneo con la hoja girada un cuarto de
vuelta. Daba 81 % de error por carácter, y sin embargo encontraba los 104 importes de la verdad.
Las palabras estaban bien leídas y el orden no.

`instant-layer explain` lo mostró en una imagen: todas las palabras en verde (OCR con buena
confianza), pero cada caja era una columna alta y angosta. Tesseract, con `--psm 3`, detecta
los renglones verticales y los lee bien, pero devuelve las palabras con su caja vertical y sin
ningún ángulo. Para `read_oriented` esa lectura era creíble: tenía más de 200 caracteres
seguros y más del 80 % de ellos con confianza alta, así que se aceptaba derecha y nunca se
consultaba el OSD. `normalize` recibía palabras de ángulo 0 apiladas en columnas y armaba
"renglones" con palabras de distintas líneas.

## El arreglo

Antes de aceptar la lectura derecha, `read_oriented` mira si la mayoría de las palabras de tres
caracteres o más son más altas que anchas. Si lo son, la hoja está girada aunque la lectura
parezca buena. En ese caso se lee la imagen girada un cuarto en cada sentido, gana la que tiene
más caracteres seguros, y las palabras vuelven a la hoja con su ángulo (90 o 270), como
cualquier texto girado del PDF.

Para una hoja girada no se consulta el OSD: con las dos lecturas alcanza, y el OSD no aporta
nada que esas lecturas no digan.

## Resultado

| caso | antes | después |
| --- | --- | --- |
| `escaneo-girado`, error por carácter | 81,1 % | 0,00 % |
| `escaneo-girado`, importes | 104/104 | 104/104 |
| OCR por hoja girada | 1 llamada (~3 s) | 3 llamadas (~8,7 s) |

Ninguna otra página del conjunto sintético cambió.

## De tres lecturas a dos

La hoja girada costaba tres lecturas: la derecha, que se descarta, y una por cada cuarto de vuelta.
La idea era decidir el sentido con la lectura derecha, y una sonda en `flow` mostró de dónde sale.
El orden de las palabras no sirve: Tesseract lee las columnas siempre de arriba abajo. Pero
justamente por eso, si el texto baja, las palabras le salen bien, y si sube, las lee cabeza abajo y
salen basura ("S6O'9LE'B6€"). En el sintético, las palabras verticales seguras (confianza ≥ 0,85)
son el 100 % cuando el texto baja y el 9 % cuando sube.

`flow` decide con eso. Con el 60 % o más de palabras seguras, el texto baja y se lee con tres
cuartos de vuelta; con el 30 % o menos, sube y se lee con uno. En el medio, o con menos de cinco
palabras verticales, se prueban los dos lados como antes, y también si la lectura elegida no
resulta creíble. Para probar el otro sentido se agregó el caso `escaneo-girado-izquierda` al
sintético.

| caso | lecturas | tiempo por hoja | error por carácter |
| --- | --- | --- | --- |
| `escaneo-girado`, antes | 3 | ~8,4 s | 0,00 % |
| `escaneo-girado`, después | 2 | ~5,7 s | 0,00 % |
| `escaneo-girado-izquierda` | 2 | ~5,6 s | 0,00 % |

La traza de OCR ahora dice cuántas veces se llamó a Tesseract (`calls`, contando el OSD).

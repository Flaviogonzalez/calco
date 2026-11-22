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

## Pendiente

La hoja girada ahora cuesta tres lecturas. Se podría bajar a dos, decidiendo el sentido con las
cajas de la lectura derecha: Tesseract ya sabe hacia dónde van las letras, y solo no lo dice.
Antes de eso hay que medir cuántas hojas giradas tiene el corpus real, para saber si el costo
importa.

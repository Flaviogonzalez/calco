# Saltear el OSD cuando la hoja ya se lee bien

Rama `exp/osd-salteo`, sale de `exp/integrado`.

## Pregunta

El detector de orientación de Tesseract (OSD) corría en cada hoja de OCR y era casi todo el 30%
de tiempo extra del engine integrado sobre la base. La gran mayoría de las hojas viene derecha.
¿Se puede no preguntarle al OSD cuando la lectura sin girar ya es creíble, sin perder ninguna
hoja girada?

## Cambio

`read_oriented` lee primero la hoja sin girar, una lectura que la guarda del OSD ya hacía
siempre que había giro. Si esa lectura tiene al menos 200 caracteres alfanuméricos leídos con
confianza ≥ 0,85, y esos son al menos el 80% del total, se devuelve sin consultar el OSD. Si
no, se pregunta al OSD y se compiten las lecturas como antes. Una hoja girada leída derecha da
basura de confianza baja, así que no pasa ese umbral. Ninguna hoja se lee más veces que antes.
La única diferencia en el desempate es que, ante puntajes iguales, gana la lectura sin girar.

## Resultado

15 carpetas del corpus completo, 18.529 hojas, 3.477 de ellas con OCR, 8 hilos:

| corrida | hojas vacías | léxico en OCR | mejoran / empeoran | tiempo |
| --- | ---: | ---: | ---: | ---: |
| `backend` + arreglo de pdfium | 37 | 0,9464 | — | 65 min |
| `exp/integrado` | 20 | 0,9671 | 226 / 0 contra la base | 85 min |
| `exp/osd-salteo` | 20 | 0,9671 | 0 / 0 contra integrado | 73 min |

La calidad es la misma (41 palabras de diferencia sobre 7,4 millones) y el tiempo baja un 14%:
el costo extra sobre la base pasa de 30% a 12%. Lo que queda es el OSD de las hojas con poco
texto o dudosas, que son justamente las que pueden estar giradas.

## Veredicto

Funciona. Mergeado en `exp/integrado`.

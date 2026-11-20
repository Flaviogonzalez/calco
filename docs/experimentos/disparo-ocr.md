# Disparo del OCR: hojas sin texto que se quedaban sin leer

**Conclusión: funciona, y el arreglo ya está en esta rama.** En la muestra de 62 PDFs
(2.232 hojas), 18 hojas sin ningún glifo no pasaban por el OCR y salían vacías, el 0,8%.
Con el disparo ampliado se recuperan unas 2.600 palabras.

## Qué se vio

El censo (`exp/censo`) encontró 19 hojas nativas que, ya normalizadas, no tenían ninguna
línea. Mirándolas una por una (`examples/vacias.rs`) aparecieron dos casos que el umbral
de `no_text_layer` no alcanzaba.

El primero son 14 hojas de un mismo documento escaneado (N.G.A. Inversiones), donde la
imagen está puesta con márgenes y cubre el 49,6% de la hoja. Como el umbral pide más del
50%, el OCR nunca corría. El segundo son 4 portadas sin glifos, con el título dibujado en
curvas, que tienen de 15 a 36 trazos. El umbral para texto en curvas pide 40, porque fue
calibrado con hojas de texto corrido y no con portadas de pocas palabras. La hoja que queda
está en blanco de verdad.

## Medición

`examples/disparo.rs` toma las hojas con menos de 20 glifos que hoy no disparan, les pasa
Tesseract y mide qué proporción de sus palabras están en el léxico de la muestra:

| categoría | hojas | palabras OCR | en el léxico |
| --- | ---: | ---: | ---: |
| imagen 25–50% | 14 | 2.528 | 0,738 |
| 10–39 trazos | 4 | 99 | 0,904 |
| en blanco | 1 | 0 | — |

Las portadas salen limpias ("METROGAS S.A. ESTADOS FINANCIEROS INDIVIDUALES CONDENSADOS…").
En cambio, el 0,738 de los escaneos sale bajo por otra causa: 4 de esas 14 hojas son tablas
apaisadas escaneadas de costado y Tesseract las lee como basura ("9707/00/11 9P SUOJUI…").
Eso es el problema de orientación, que se mide en `exp/ocr-orientacion`.

## El cambio

En `adapter-pdf/src/measure.rs`, una hoja **sin ningún glifo** dispara `no_text_layer` con
una imagen que cubra más de un cuarto de la hoja o con 10 trazos o más. Para las hojas con
algunos glifos no cambia nada: ahí sigue la regla anterior (menos de 20 glifos, más del 50%
o 40 trazos), porque correr el OCR sobre una hoja con texto nativo podría duplicarlo. Hay
dos tests nuevos con los casos reales.

Falta correrlo sobre el corpus completo para contar cuántas hojas cambian, y revisar que
ninguna hoja sin glifos con una tabla vacía genere palabras inventadas.

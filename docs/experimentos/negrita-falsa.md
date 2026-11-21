# La negrita falsa se comía una letra de cada `ll`

Rama `exp/negrita-falsa`, sobre `exp/integrado`. **Funciona, y es el arreglo de más alcance
hasta ahora: toca un tercio de las hojas nativas.**

## Cómo apareció

En `exp/cortes-lexico` la corrección por léxico parecía ganar casi un punto de líneas exactas,
pero todos sus aciertos eran del mismo tipo: `Guil·ermo`, `aquel·as`, `detal·an`. A esas
palabras les faltaba una `l`, y el corte caía donde debería estar la letra perdida.

## El bug

Algunos generadores simulan la negrita dibujando cada glifo dos veces, apenas corrido, y
`normalize` descarta la copia: mismo texto y menos de 0,25 × tamaño entre los dos orígenes. Una
`l` (o una `i`) mide menos que eso en muchas fuentes, entonces en `ll` la segunda se tomaba como
copia de la primera y desaparecía. Lo mismo pasaba con `ii` en los numerales: `(ii)` salía como
`(i` + `)`.

Ahora la copia además tiene que caer sobre el original, a menos de medio ancho de corrimiento.
La negrita simulada se corre una fracción de punto, mientras que la segunda letra de `ll` empieza
donde termina la primera. El cambio está en `fake_bold` (`normalize/src/words.rs`), con el test
`a_narrow_double_l_is_not_fake_bold`.

## Medición

`lab/examples/negrita.rs` vuelve a normalizar la geometría guardada de las hojas nativas y la
compara con la normalización de la corrida, así que no hace falta repetir el OCR. Las palabras
que cambian se miden contra el léxico de `adapter-pdf`.

| corrida | hojas nativas | cambian | documentos | palabras que se van (en el léxico) | palabras que llegan (en el léxico) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 15 carpetas | 15.052 | 4.953 | 195 | 21.871 (33,1 %) | 11.512 (58,7 %) |
| 40 carpetas | 40.727 | 9.923 | 528 | 63.707 (26,8 %) | 26.101 (65,2 %) |

Se van fragmentos (`detal`, `desarrol`, `mil`, `ones`, `Guil`, `ermo`, `(i`) y llegan las palabras
enteras: `millones` (1.304 veces en las 40 carpetas), `detallan`, `desarrollo`, `aquellos`,
`NIIF`, `(ii)`, `(iii)`. Las que llegan y no están en el léxico son todas reales (`Guillermo`,
`Pistrelli`, `calle`, `Carrillo`, `detallada`); no aparece ningún doble falso del tipo
`TToottaall`. También se van unos 10.700 `.` sueltos de las 40 carpetas: los puntos guía nativos
ahora salen como una corrida entera en lugar de puntos aislados, que es lo que dice el PDF.

En el arnés de cortes, con el mismo criterio, la regla sola pasa de 0,8261 a 0,8433 de líneas
exactas (`cortes-lexico.md`).

## Conclusión

Mergear. El cambio es de una línea, tiene su test y cambia texto roto por texto correcto en un
tercio de las hojas nativas sin regresiones visibles. Como cambia la salida de muchas hojas, las
comparaciones byte a byte contra corridas anteriores dejan de valer como control.

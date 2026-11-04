# Inventario de Layout: física de la página y supuestos de dominio

Estado: inventario (2026-10-24), con el primer corte hecho: `layout::Profile` elige
estrategias y criterios del juez, y lo elige el usuario con `engine --profile` (ver
[Lo hecho](#lo-hecho)). Los umbrales de convención y la región todavía no son del perfil.

## Por qué

Leer la geometría de una hoja (qué glifos son una palabra, qué hueco separa columnas, qué
franja es una celda) no depende de qué documento es: vale igual para un balance que para una
novela. Lo que sí depende es qué lectura se prefiere cuando la hoja admite más de una. Un
bloque de versos con números de línea a la derecha se lee como poema o como tabla de dos
columnas, y las dos lecturas son coherentes con lo dibujado.

Hoy las dos cosas viven juntas en `layout` (y en parte en `outline` e `ir::token`), y el
repertorio se calibró sobre el corpus CNV. Este inventario recorre cada pieza y la clasifica,
para separar después el **repertorio** (del engine) del **perfil** (qué estrategias corren,
cómo decide el juez y con qué umbrales, elegido por quien usa el engine).

## Las clases

| Clase | Qué quiere decir | Qué hacer con ella |
|---|---|---|
| **física** | Evidencia de cómo se dibuja la hoja, válida para cualquier documento | Queda fija en el repertorio |
| **convención** | Costumbre tipográfica general que algunos géneros rompen (un título es más grande, las notas van al pie) | Queda en el repertorio con umbrales que el perfil puede mover |
| **balance** | Toma las cantidades (`ir::token::is_quantity`) como evidencia de estructura tabular, o supone formas de estados contables | Pasa al perfil: activarla, apagarla o cambiar su prioridad |
| **región** | Supone un idioma o un formato local (fechas, monedas, idioma del OCR) | Pasa al perfil o a la configuración del adaptador |

Una aclaración sobre la clase **balance**. `is_quantity` mira la forma del token y no lo que
significa, así que en sí no es dominio: un libro también tiene números de página, años y
versículos. El supuesto de dominio no está en reconocer cantidades, sino en usarlas como la
evidencia más fuerte de que hay una tabla, y en decidir dónde empieza y termina una tabla por
dónde están sus cantidades.

## Resumen

| Pieza | física | convención | balance | región |
|---|---|---|---|---|
| Lectores (10) | 6 | 3 | 3 | — |
| Estrategias (6) | 1 | — | 5 | — |
| Criterios del juez (18) | 9 | 2 | 7 | — |
| Fase de documento y `outline` (9) | 4 | 5 | — | — |
| Tipado de tokens y OCR (5) | 1 | — | 1 | 3 |

En los lectores, `lattice` y `stream` cuentan como física y también como balance, porque
casi todas sus reglas son geométricas pero dos o tres deciden por cantidades.

El sesgo está sobre todo en dos lugares. El primero es el juez: los criterios que vienen
después de los de física son casi todos de tablas con cantidades. El segundo es el
repertorio: cinco de las seis estrategias proponen distintas maneras de encontrar tablas, y
ninguna propone otra cosa que tablas y texto corrido.

## Lectores

Son las piezas que todas las estrategias combinan.

| Lector | Qué hace | Clase |
|---|---|---|
| `words` | Glifos → palabras → renglones, por los huecos entre glifos | física |
| `runs` | El formato de cada tramo: familia, tamaño, color y peso de los glifos; subrayado, tachado, resaltado, vínculo y superíndice por lo que la hoja dibuja alrededor | física |
| `format` | Alineación, sangrías e interlineado de un párrafo contra la caja de texto | física |
| `regions` | Marcos (trazos que cierran un rectángulo), canales verticales entre flujos de texto con interlineado propio (`FLOW_ROWS` = 4 renglones o más) | física |
| `lattice` | Un marco con bordes interiores → grilla, por sus trazos | física, salvo dos reglas de **balance**: "un registro es una etiqueta en la primera columna y un valor en otra" decide cuántas filas hay en una franja, y "la cabecera son las filas antes de la primera con cantidades" |
| `stream` | Tabla por canales en blanco, como el modo *stream* de Tabula | física en los canales; **balance** en que un renglón de tabla necesita un valor después de la primera frase (un valor solo al principio es una llamada de nota) y en el puente `BRIDGE` entre secciones de un balance |
| `table` (`Tables::Numbers`) | Columnas por los bordes derechos de los números que se repiten (3 o más), región desde el primer renglón con un número en columna | **balance**: es la detección por cantidades en estado puro |
| `blocks::is_heading` | Encabezado: hasta 3 renglones y 200 caracteres, con letras, 1,15 veces el cuerpo o todo en negrita sin punto final | **convención**: en un libro, una cita en negrita o un epígrafe lo cumplen |
| `lists` | Párrafos seguidos con el mismo tipo de marcador (`•`, `-`, `1.`, `a)`, `(iv)`), alineados y numerados en orden | **convención** |
| Texto girado (`lib.rs`) | El texto con ángulo va al final de su hoja, fuera del flujo | **convención**: en un balance son sellos y firmas; en otros documentos, rótulos de ejes o tablas apaisadas |

## Estrategias

Cada una propone una lectura entera de la hoja (`Strategies::standard`):

| Estrategia | Cómo lee | Clase |
|---|---|---|
| `regions` | Regiones de `regions`; tablas por números | **balance** (por `Tables::Numbers`) |
| `lattice` | Todos los marcos; los de bordes interiores como grilla, filas por franjas | **balance** (por `Tables::Numbers` afuera de los marcos) |
| `lattice_lines` | Como `lattice`, pero cada renglón con valores es una fila | **balance** |
| `stream` | Regiones; tablas por canales en blanco | física, con los supuestos de `stream` |
| `lattice_stream` | Grilla en los marcos, canales afuera | **balance** (por `lattice`) |
| `linear` | La hoja entera como una región, de arriba hacia abajo; tablas por números | **balance**, y existe como referencia |

Todas comparten la misma lectura de texto, así que el texto corrido no tiene alternativas que
compitan. Una novela a dos columnas, por ejemplo, depende de que `regions` vea el canal entre
las columnas, y ninguna estrategia propone otro orden de lectura.

## Criterios del juez

El perfil `estados-contables`, en orden estricto: decide el primero que distingue entre las propuestas.

| # | Criterio | Qué cuenta como falta | Clase |
|---|---|---|---|
| 1 | `coverage` | Palabras perdidas o repetidas | física |
| 2 | `phrases` | Un corte entre celdas que parte una frase (aire de un espacio, sin trazo en el medio); dos cantidades seguidas no son frase | física, con una excepción de **balance** |
| 3 | `rulings` | Una parte atravesada por un trazo | física |
| 4 | `columns` | Un borde de grilla que separa texto y ninguna tabla representa | física |
| 5 | `prose` | Dos filas seguidas de una sola celda casi tan ancha como la tabla | **convención** |
| 6 | `interior` | Una fila sin etiqueta ni cantidades con filas de valores abajo: la cabecera de otra tabla | **balance** |
| 7 | `dangling` | Filas después de la última con cantidades | **balance** |
| 8 | `continuity` | Dos tablas seguidas con las columnas de valores en los mismos bordes son una (el código lo dice: "las secciones de un balance") | **balance** |
| 9 | `headed` | Una celda de cabecera con una cantidad que no sea un año | **balance** |
| 10 | `orphans` | Texto pegado a una tabla con una cantidad alineada a una de sus columnas | **balance** |
| 11 | `packed` | Dos cantidades en un mismo renglón de una celda, sin letras | **balance** |
| 12 | `gutters` | Una parte que cruza un canal en blanco | física |
| 13 | `fit` | Palabras que se salen de su columna | física |
| 14 | `astride` | Un rótulo de cabecera centrado sobre varias columnas que no las abarca | física |
| 15 | `stacked` | Dos celdas o más con varios renglones de cantidades a la misma altura | **balance** |
| 16 | `split` | Dos filas más pegadas que el paso típico que se completan sin chocar | física |
| 17 | `spacing` | La primera o la última fila despegada más de 3 veces el paso típico | **convención** |
| 18 | `simplicity` | Cuántas partes usa la propuesta | física |

Lo que el juez no puede decidir (dos lecturas distintas con las mismas faltas) va a
cuarentena como `ambiguous_reading`. Esa regla es física y conviene que quede así para
cualquier perfil.

El orden también es una decisión de perfil. Que `phrases` vaya antes que `rulings` dice que
"un texto que sigue" es mejor evidencia que "una raya en el medio", y eso es general. En
cambio, que los criterios de tablas con cantidades (6 a 11) vayan antes que `gutters` y `fit`
dice que, entre una tabla mal cortada y un párrafo que cruza un canal, preocupa más lo
primero, y eso es una prioridad de balance.

## Fase de documento y jerarquía

| Pieza | Qué hace | Clase |
|---|---|---|
| Encabezados y pies (`document.rs`) | Un texto igual (con los números como comodín) en el 15% de arriba o de abajo de 3 hojas o más | **convención** (`REPEATED_ON`, `EDGE`) |
| Notas al pie (`document.rs`) | Un párrafo chico en el 35% de abajo que empieza con la llamada de un superíndice de esa hoja | **convención** (`FOOT`); las notas al final de capítulo no se buscan |
| Secciones (`document.rs`) | Hojas seguidas del mismo tamaño | física |
| `outline` · `declared` | Lo que declaró el adaptador manda; los niveles se acotan a 6 | física (es el contrato) |
| `outline` · `repeated` | Lo que se repite en 3 hojas o más pasa a párrafo | **convención** |
| `outline` · `size_classes` | Agrupa encabezados por tamaño, a menos de un 5% la misma clase | **convención** |
| `outline` · `cover_title` | Lo más grande que solo está en la primera hoja es el título | **convención**: en el corpus CNV acierta poco, porque la primera hoja suele ser una carátula o una legalización (ver el README) |
| `outline` · `cap` | Junta clases vecinas hasta que entren en 6 niveles | física (es el contrato) |
| Estilos inferidos (`front`) | Agrupa por formato dominante; un estilo por nivel de encabezado | física; los nombres ("Cuerpo", "Encabezado N") son presentación, no análisis |

## Tipado de tokens y OCR

| Pieza | Qué supone | Clase |
|---|---|---|
| Separadores (`ir::token`) | Un separador seguido de tres dígitos agrupa miles; si aparecen los dos, el último es decimal. `1.234` se lee como miles | física: está pensado para no depender del idioma, y el texto original viaja igual |
| Fechas (`ir::token::date`) | `30/06/2026` es día primero; `2026-06-30` también se lee | **región**: en Estados Unidos, `06/30/2026` no se reconoce y `03/04/2026` se lee al revés |
| Monedas (`ir::token::CURRENCIES`) | `US$`, `U$S`, `$`, `R$`, `€`, `£`, `USD`, `EUR`, `ARS` | **región** |
| Años (`judge::year`) | Cuatro dígitos que empiezan con 19 o 20 no son una cantidad en una cabecera | **balance**: sirve para las columnas por ejercicio |
| OCR (`engine/src/pipeline.rs`) | Tesseract con el modelo `spa` | **región**: lo elige el binario, no el documento |

## Lo que falta en el repertorio para otros géneros

Que un perfil pueda apagar los criterios de balance no alcanza: para leer bien un libro hacen
falta lecturas que hoy no existe nadie que las proponga. Lo que no encontré en el código:

- **Leyendas de figuras.** El PDF arma cada `Figure` con `caption: vec![]`, y nada empareja el
  texto de debajo de una imagen con ella. El docx sí las lee (estilo `Caption`).
- **Versos y texto con cortes de renglón significativos.** El texto se agrupa en párrafos
  corridos; no hay una lectura que conserve los renglones.
- **Capitulares, notas al margen y glosas.** Una letra grande al comienzo de un párrafo sale
  como encabezado o bloque suelto, y el texto al costado del cuerpo depende de que `regions`
  lo separe.
- **Notas al final de capítulo**, y notas al pie que siguen en la hoja siguiente.
- **Otro orden de lectura que el de arriba hacia abajo por regiones.** Todas las estrategias
  ordenan igual, así que el juez no tiene alternativas que comparar.

## Propuesta de corte

El perfil sería un valor que el host le pasa al reconstructor. Tendría cuatro partes,
siguiendo el patrón que ya usan `Rules::standard().without(...)` y
`Strategies::standard().without(...)`:

1. **Estrategias**: cuáles corren. El perfil "estados contables" es el actual; uno "documento
   general" no tendría `linear` ni la detección por números en todas, y sumaría las lecturas
   que falten cuando existan.
2. **Juez**: qué criterios y en qué orden. Los de física (1 a 4, 12 a 14, 16, 18) van en todos
   los perfiles; los de balance solo en el de balance.
3. **Umbrales de convención**: `REPEATED_ON`, `EDGE`, `FOOT`, los de `is_heading` y los de
   `outline`. Por defecto, los de hoy.
4. **Región**: formato de fecha, monedas e idioma del OCR. Probablemente esto no sea del
   reconstructor sino de la ingesta, porque lo usan también el adaptador de PDF (el OCR) y
   cualquier formato que tipifique celdas: `ir::Cell::new` le pone a cada celda su valor con
   `ir::token::value`, también en docx y Pandoc.

Con los cursores, el corte se mantiene igual: el repertorio son los cursores y el perfil es
qué preguntas se hacen y cómo decide el juez local. Conviene que el juez local reciba sus
criterios del perfil desde la fase 1, como ya hace el juez de hoy.

## Lo hecho

El juez ya no tiene criterios propios: `Judge::new(nombres)` los recibe en orden de
prioridad, y `Judge::standard` desapareció. Un nombre desconocido o repetido es un error.
Las listas viven en `layout::Profile`, que por ahora tiene dos perfiles con nombre:

- `estados-contables` (por defecto): todas las estrategias y los 18 criterios en el orden de
  siempre, así que la salida no cambia.
- `general`: sin `linear` y sin los criterios de balance (6 a 11 y 15). Conserva el orden
  relativo de los demás.

El perfil lo elige el usuario (`engine --profile general run ...`); no se deduce del
documento. Entra en el nombre del reconstructor (`layout@0.1.0:general`), así que queda en
el linaje, y `engine debug` lo lee de ahí para inspeccionar cada documento con el perfil con
que se armó. Sobre una ruta, `debug` solo reutiliza los documentos de ese perfil.

Una primera corrida sobre 6 empresas del corpus CNV (708 hojas) muestra que el perfil pesa:
con `estados-contables` van 11 hojas a cuarentena por `ambiguous_reading`, y con `general`,
31. Es lo esperable, porque los criterios de balance son los que desempatan tablas con
cantidades y el perfil general todavía no tiene criterios propios que los reemplacen.

## Preguntas abiertas

- El nombre del perfil alcanza para el linaje mientras los perfiles sean fijos. Si el usuario
  pudiera armar uno propio (criterios a mano), haría falta el hash de la lista.
- ¿La región (fechas, monedas, idioma) va en el perfil o en la ingesta, junto a la metadata
  del blob?
- ¿Qué corpus valida el perfil "documento general"? Sin uno que no sea de balances, cualquier
  cambio de prioridades se mide solo contra el CNV.

# instant-layer

Engine genérico de documentos: recibe blobs y entrega un árbol de bloques con la estructura
visual resuelta. Cada formato entra por un adaptador; hoy hay de PDF, docx, Pandoc y zip. El diseño está en el artifact "Pipeline de PDFs por brokers"; lo que lo validó, en
[`spike/`](spike/README.md).

## Workspace

Un solo binario y cada pieza como crate de librería. El núcleo (`router`) no conoce ninguna
tecnología: habla con dos traits de `broker`, `Adapter` (un formato → frontend, backend o
blobs anidados) y `Reconstructor` (backend → frontend). El binario arma el registro.

```text
crates/
├── engine/       el binario: CLI + pipeline
├── ir/           contratos (frontend y backend, versionados), mensajes, Hash (multihash SHA2-256)
├── broker/       traits Adapter y Reconstructor; Ctx con el pool de hilos y los blobs
├── store/        blob store por contenido, linaje y cuarentena en disco
├── router/       identifica cada blob por sus bytes y se lo pasa al adaptador que lo reclama
├── adapter-pdf/  pdfium: revisiones incrementales, geometría por página, pasadas (con el OCR
│                 de Tesseract), marcadores
├── adapter-docx/ hoja de estilos, secciones, listas, notas y tablas de Word, directo al frontend
├── adapter-pandoc/ el AST de Pandoc (JSON); con el binario, HTML, EPUB, ODT y RTF
├── adapter-zip/  cada archivo vuelve al router; los paquetes de documento no se desarman
├── layout/       reconstructor, del backend de un documento a su frontend
├── outline/      jerarquía del documento (título y subtítulo a `meta`, niveles) por reglas
└── front/        lo que el host le hace a todo frontend: jerarquía y estilos inferidos
schema/           JSON Schema de cada contrato, generado desde `ir` y verificado por sus tests
spike/            código descartable (pdfium, layout de Polledo, censo); fuera del workspace
```

El Ensamblador que estaba previsto ya no hace falta: Layout entrega el documento entero.

## Uso

Los binarios y modelos de terceros no se versionan. `vendor/fetch-pdfium.sh` baja pdfium
(o se apunta `$PDFIUM_LIB_DIR` a otra carpeta) y `vendor/fetch-tessdata.sh` el modelo de OCR
en castellano (`tessdata_best`). Tesseract se instala aparte
(`winget install --id UB-Mannheim.TesseractOCR -e`, o `$TESSERACT` con la ruta al ejecutable);
sin él, el pipeline corre igual y las páginas escaneadas van a cuarentena.

```sh
sh vendor/fetch-pdfium.sh
sh vendor/fetch-tessdata.sh
cargo test
cargo run -- ingest ../cnv-etl/pdfs/30538748478     # un blob.stored JSON por línea
cargo run --release -- run ../cnv-etl/pdfs           # un document.ready por línea
cargo run --release -- --format yaml run <ruta>      # los documentos enteros, en YAML (o json, uno por línea)
cargo run -- show <hash>                             # un documento ya guardado (--format yaml)
cargo run --release -- --jobs 4 run <ruta>           # hilos del Ctx (por defecto, núcleos lógicos / 2)
cargo run -- lineage <hash>                          # de dónde salió un blob
cargo run --release -- debug <ruta|hash> --pages 3,5  # qué hizo el engine con cada hoja y por qué
cargo run --release -- --format json debug <ruta>    # lo mismo, un hallazgo JSON por línea
cargo run --release -- debug <carpeta> --summary     # hallazgos contados en muchos documentos
cargo run --release -- debug --list-probes           # las sondas: linaje, contrato, geometría…
cargo run --release -- debug <ruta> --pages 3 --visual <dir>  # cada segmento como imagen, con index.html
cargo run --release -- --dry-run debug <ruta>        # con un store temporal: no deja nada
cargo run --release -- run --debug <ruta>            # al final, el resumen de las sondas
cargo run -p layout --example show -- <pdf> 4        # el layout de una página, como texto
cargo run -p layout --example scripts -- <store> <jsonl>  # los tramos chicos, para calibrar los índices
```

Cada adaptador es una feature de `engine` (`pdf`, `docx`, `pandoc`, `zip`; todas por
defecto). Un binario sin pdfium ni Tesseract se arma con `cargo build -p engine
--no-default-features --features docx,zip`, y entonces un PDF queda como `unrecognized`. El
adaptador de Pandoc lee el AST en JSON (`pandoc -t json`) sin nada más; si encuentra el
binario (`$PANDOC` o el PATH), también lee HTML, EPUB, ODT y RTF a través de él.

El store por defecto es `./.store` (o `$INSTANT_LAYER_STORE`, o `--store DIR`). Los blobs JSON
(geometría, layouts) se guardan comprimidos con deflate; el hash es siempre el del contenido
sin comprimir.

## Contratos

El engine entrega un documento por cada blob, sin páginas en el contrato ni en ningún
mensaje. Hay dos niveles:
el **frontend** (`ir::Document`, versión `FRONT_VERSION`) es la vista para el usuario, un
árbol de bloques en orden de lectura; el **backend** (`ir::Back`) es la geometría de cada
superficie del documento (una hoja de PDF, una diapositiva), con su `SurfaceGeometry` en el
store. Una superficie es un plano de coordenadas, no una unidad de trabajo: el paralelismo
por página queda adentro de quien produce el backend.

El frontend v4 tiene la forma del AST de Pandoc (`pandoc-types` 1.23) más lo que Pandoc
descarta, y está en [`schema/front.schema.json`](schema/front.schema.json) con un ejemplo
completo en [`schema/example.front.json`](schema/example.front.json). Un `Document` tiene
`meta` (título, subtítulo, autores, fecha, asunto, palabras clave), `styles` (la hoja de
estilos, declarada o inferida, con el formato resuelto), `sections` (hoja, márgenes,
columnas, encabezados y pies, desde un bloque), `blocks` y `notes`. Todo texto es `text` más
`runs`, tramos que se reparten el texto con su formato completo (familia, tamaño en puntos,
color, negrita, cursiva, subrayado, tachado, índices, versalitas, resaltado, vínculo, nota,
confianza de OCR), y cada bloque de texto trae su estilo y su formato de párrafo
(alineación, sangrías, espaciado, interlineado). Las tablas tienen grilla implícita, como en
Pandoc, y cada celda dice su `col`, sus `blocks` y el `text` y el valor que salen de ellos.
Las listas, las tablas y las notas contienen bloques. Lo redundante se deriva en un solo
sentido, y `Document::check` verifica lo que el esquema no puede expresar (que los tramos
cubran su texto, la columna de cada celda, que existan los estilos y las notas que se
nombran); el pipeline lo corre sobre cada documento y avisa si alguno no cumple.

Cada bloque guarda su procedencia como una lista de regiones (`surface` + caja), así que una
tabla que sigue en la hoja siguiente es un solo bloque. Lo que no se pudo resolver es un
bloque `gap` en el lugar donde estaría. Un adaptador que tiene la jerarquía declarada pero
no el frontend completo (los marcadores de un PDF) la entrega aparte como `ir::Toc`, que es
parte del frontend. Los esquemas están en [`schema/`](schema/); si un
contrato cambia, `UPDATE_SCHEMAS=1 cargo test -p ir` los regenera y el diff muestra qué
cambió.

## IR geométrica (v1)

Coordenadas en puntos, en el espacio de visualización: la página como se ve, con `/Rotate`
aplicado y el origen arriba a la izquierda de la CropBox. Glifos con ángulo (horario, 0 =
lectura normal), trazos finos con color, rectángulos de relleno (sin fondos de página) e
imágenes. Una palabra de OCR entra como un glifo con la palabra entera y su confianza.
Agregar campos opcionales no rompe; cambiar el significado de uno obliga a subir `IR_VERSION`.
Un test procesa dos veces el mismo PDF en stores separados y exige los mismos hashes, y el
linaje de cada extracción registra la versión de pdfium.

## Adaptadores sobre el corpus CNV

Sobre 1.031 archivos (515 `.pdf` y 516 `.json`), en 12 segundos en release: 491 PDFs únicos
(22 están repetidos en varias presentaciones), 199 con actualizaciones incrementales cuyo
original se corta y se reinyecta (los 199 abren en pdfium), 2 `.docx` subidos como PDF (que
ahora reclama el adaptador de docx por sus bytes) y los `.json` como `unrecognized` (ningún
adaptador los reclama). La detección de
revisiones coincide archivo por archivo con el censo del spike, descontando los linealizados.

De un PDF con actualizaciones se procesa el original; el archivo completo solo sigue si sus
revisiones cambiaron la cantidad de páginas (una firma no las cambia). En el corpus eso pasa
en 2 PDFs, así que salen 493 backends. 37 de los PDFs traen marcadores.

## Cobertura de patrones

| Patrón | Cobertura |
| --- | --- |
| `no_text_layer` | pasada `ocr` (Tesseract, `spa`, 300 dpi, una palabra por glifo con confianza) |
| `invisible_text_over_image` | Layout: el OCR previo ya está en la IR y no se repite |
| `loose_glyphs` | Layout: el PDF no dibuja espacios y las palabras se cortan por geometría |
| `unmapped_font` | sin cobertura: cuarentena (3 páginas en el corpus) |

## La frontera de los adaptadores

Los adaptadores y los reconstructores no ven el store entero: ven un `Ctx`, con hilos y un
store direccionado por contenido (`broker::Blobs`: guardar con linaje, leer por hash). Ni la
cuarentena, ni el índice de derivados, ni la carpeta. Lo que devuelven es un `ir::Adapted`
(un blob anidado, un backend guardado con su `Toc`, o el frontend por valor con los papeles
que declara) más los casos no resueltos; un reconstructor devuelve el `Document` por valor.
El host (`engine`) es el único que escribe el frontend: lo termina con `front` (jerarquía y,
si el formato no declara estilos, la hoja inferida), lo guarda con el linaje
`<adaptador o reconstructor> | front@…` y lo emite.

Todo lo que cruza esa frontera tiene esquema en [`schema/`](schema/): `adapted`, `unresolved`
y `lineage`, además de los contratos. El estado de las reglas de `outline` también
(`outline.schema.json`, regenerado con `UPDATE_SCHEMAS=1 cargo test -p outline`). Así, correr
un adaptador en otro proceso o en wasm es serializar los mismos mensajes, y el `Ctx` pasa a
ser un puñado de llamadas al host. Las estrategias de Layout (y los cursores) no cruzan esa
frontera: se llaman por segmento y son de un solo reconstructor.

## Paralelismo

El engine le presta hilos a cada adaptador y reconstructor por el `Ctx` (`par_map`, con un
estado por hilo; ver también [la frontera de los adaptadores](#la-frontera-de-los-adaptadores)). El de PDF extrae las páginas en serie, porque pdfium serializa todas sus
llamadas detrás de un mutex global, y corre las pasadas en el pool con un OCR por hilo; el
render de una página (~0,1 s) pasa por el mutex, pero Tesseract es un proceso aparte. Sobre
un escaneo de 22 páginas en 8 núcleos físicos: 64 s con 1 hilo, 17 s con 4, 15 s con 8 y
21 s con 16. El modelo `tessdata_best` es de punto flotante y satura los núcleos físicos, por
eso el valor por defecto es la mitad de los lógicos. Los hashes son idénticos con 1 y con 16
hilos.

Como los documentos pasan de a uno, la extracción de un PDF ya no se superpone con el OCR
del anterior. Sobre 15 carpetas del corpus el efecto no se distingue del ruido: el mismo
código tardó entre 54 y 91 s en corridas distintas.

## Extracción sobre el corpus CNV

493 PDFs → 21.097 páginas en 344 segundos (release, un hilo), sin páginas en cuarentena.
Patrones: 3.949 páginas sin capa de texto, 210 con glifos sueltos, 96 con OCR previo
invisible y 3 con fuente sin mapeo. La geometría cruda ocupa 585 MB comprimida (8,6 GB en
JSON plano; ~500 KB por página sin comprimir).

## Pasadas sobre el corpus CNV

21.097 páginas → 21.094 superficies dibujadas en 77 minutos con 8 hilos; las 3 restantes son
las de fuente sin mapeo, en cuarentena. El OCR corrió en las 3.949 páginas escaneadas sin
fallas: 1,5 millones de palabras (mediana de 357 por página; 3 páginas en blanco), confianza
mediana 0,96 y 7,1% por debajo de 0,6. De los 72.394 importes con formato `1.234.567`, el
10,5% tiene confianza menor a 0,8: el intérprete tiene que tratar esos valores con cuidado.

## Layout: de backend a documento

El adaptador de PDF guarda el `Back` de cada documento y el engine se lo pasa a Layout, que
le devuelve el `Document`; el engine lo termina con `front` y lo guarda. Layout corre en dos
fases. La local arma el layout de cada superficie sin mirar las demás: encabezados, párrafos,
tablas y figuras, en orden de lectura, con el texto girado (sellos, márgenes) al final de su
hoja. La de documento concatena las superficies, deja un bloque `gap` donde una página quedó
en cuarentena y saca los encabezados y pies de página, las notas y las secciones. Los
encabezados salen sin nivel: la jerarquía (con lo que declare el `Toc`) y los estilos los
pone el host.

Con el v4, la fase local arma además el texto con tramos: cada palabra trae la familia, el
tamaño y el color de sus glifos, y lo que la hoja dibuja alrededor dice el resto (una raya
fina debajo es subrayado, una que la cruza es tachado, un rectángulo de color detrás es
resaltado, una anotación de vínculo encima es el vínculo, y un tramo pegado más chico y más
alto que su línea es un índice). El formato de párrafo sale de las líneas contra la caja de
texto de la hoja, las rayas sueltas son bloques `rule`, los párrafos seguidos con marcadores
(`a)`, `1.`, `(iv)`, `•`) son listas, y cada figura lleva su imagen en el store. La fase de
documento saca los encabezados y pies de página (el mismo texto, con los números como
comodín, en el borde de 3 hojas o más) y las notas al pie (un párrafo chico al pie que
empieza con la llamada de un índice de su hoja), arma las secciones con los márgenes típicos
de sus hojas e infiere la hoja de estilos: los bloques que se ven igual comparten un estilo,
el más usado es "Cuerpo" y los encabezados de cada nivel tienen el suyo.

Sobre 15 carpetas del corpus (20 documentos, 1.732 superficies), todo el texto del v3 sigue
en el v4. De las 655.378 palabras, faltan 71.162 en el cuerpo: 70.006 están en los
encabezados y pies, que se guardan una sola vez por sección en vez de repetirse en cada hoja,
o eran marcadores que pasaron a la numeración de una lista, y las 1.156 restantes son los
números de página de esos pies. Salen 150 listas, 498 rayas, 1.124 tramos subrayados, 238
resaltados, 5.839 celdas con fondo, las 1.554 figuras con su imagen y 158 secciones, y los
20 documentos pasan `Document::check`. Los vínculos de un PDF se leen con lopdf (las
anotaciones `/Link` con `/URI`): la enumeración de pdfium corrompe su estado cuando hay
varios documentos abiertos a la vez.

Las tablas tienen grilla: la columna 0 es la de etiquetas, las celdas de cabecera que
abarcan varias columnas llevan `span`, y cada fila trae su estilo como dato (negrita,
sangría y rayas que la separan de la anterior; 2 es doble raya). Cada celda guarda el texto
tal como se lee y, si la forma lo permite, el valor: número decimal exacto en texto canónico
(`(582.217.367)` → `-582217367`), importe con moneda, porcentaje o fecha ISO. La confianza
de OCR baja hasta la celda y el bloque (la menor de sus palabras).

Todas las reglas son geométricas y están documentadas en `crates/layout/src/table.rs`:

- **Columnas.** Las marcan los bordes derechos (o los centros) de números aislados, es decir
  separados de sus vecinos. Un número pegado a sus palabras es parte de una oración. Las
  columnas se recalculan con las líneas de cada tabla, para que una no herede las de otra.
- **Tablas chicas.** Una columna con dos apariciones alcanza si está en filas con varios
  números, y una sola fila con tres números ya es una tabla.
- **Rellenos.** Los rellenos (`-`, `-.-`) ubican columnas pero no abren una tabla.
- **Etiquetas partidas.** Se unen por interlineado, incluida la sangría francesa.
- **Cabeceras.** Pueden tener el rótulo de la columna de etiquetas en la misma línea
  ("RESULTADOS … Pesos"), y una línea de años sin separador ("2026 2025") es cabecera.
- **Corte de palabras.** Las líneas con espacios reales cortan ahí. Las que no los tienen
  (glifos sueltos) cortan en el salto más grande entre los huecos de la línea. Medido con
  `examples/wordgap.rs`, que quita los espacios de 1.669 páginas nativas y compara: la
  cobertura de los cortes pasa de 0,982 con el umbral fijo del spike a 0,999, con la misma
  precisión.

Sobre las 21.094 IR del corpus, Layout corre en 8 segundos con 16 hilos (mediana de 1,7 ms
por página) y da el mismo hash en dos corridas. Salen 22.800 tablas en 12.047 páginas, con
236.685 filas. Como medida de calidad sin anotaciones se cuentan los importes con separador
de miles: el 94,9% cae dentro de una tabla. Del 5,1% que queda afuera, buena parte son
importes dentro de oraciones ("siniestros pendientes por $ 17.485.679"). Las celdas con dos
importes, que delatan una columna mal resuelta, son 1.060 en 318 páginas (0,24%). Polledo
(`tests/layout.rs`) sale igual que en el spike, y también las páginas donde el spike fallaba:
cabeceras con celdas de varias columnas, la etiqueta en la línea de la cabecera y la sangría
francesa.

Límites conocidos:

- **Orden de lectura.** Es de arriba hacia abajo: dos columnas de texto salen como bloques
  separados, pero intercalados por altura.
- **Tablas de solo texto.** Sin columnas de números, una tabla sale como párrafos.
- **Celdas desalineadas.** Las celdas centradas verticalmente en filas altas quedan en
  líneas distintas y parten la fila.
- **Cabeceras de varias líneas.** Una cabecera de varias líneas queda como varias filas de
  cabecera, sin unir cada celda en vertical.
- **Escaneos girados.** Hay 274 páginas de OCR (7%) con confianza mediana menor a 0,6. Son
  escaneos con el texto girado dentro de la imagen, y Tesseract los lee sin detectar la
  orientación. Es un arreglo de la pasada de OCR; mientras tanto, la confianza baja llega
  hasta el layout.

## Jerarquía (`outline`)

Como en Google Docs, el título y los subtítulos del documento van aparte, y los encabezados
tienen a lo sumo 6 niveles que dicen su lugar en la estructura, no el tamaño de la letra. Un
docx o un EPUB declaran esa jerarquía; un PDF casi nunca, y hay que deducirla. Las dos cosas
pasan por `outline`, que corre el host (`front`) sobre todo frontend: los adaptadores solo
declaran papeles (`ir::Declarations`). Lo declarado manda y, en lo reconstruido, las reglas
deciden el resto, en orden:

| Regla | Qué hace |
| --- | --- |
| `declared` | lo que declaró el adaptador; un nivel más hondo que 6 queda en 6, y lo no declarado va debajo |
| `repeated` | el mismo texto en 3 hojas o más (encabezado de página, firma) pasa a párrafo |
| `size_classes` | agrupa por tamaño relativo; a menos de un 5% es la misma clase |
| `cover_title` | lo más grande que solo está en la primera hoja: título y subtítulos |
| `cap` | si sobran clases, junta las vecinas más parecidas hasta quedar en 6 |

Un frontend que entrega un adaptador pasa solo por `declared`: no se adivina nada que el
formato no declare. Lo declarado entra por los estilos de un formato con frontend, o por
`outline::declare`, que
empareja cada entrada de un `Toc` con el bloque de su página que tiene el mismo texto. No
todo marcador es jerarquía: hay PDFs con un marcador por párrafo o por nota al pie, y otros
con los nombres de los archivos que se unieron. Un marcador de más de 20 palabras o que
termina en punto no se declara, y un nombre de archivo no coincide con ningún bloque. En los
PDFs del corpus con marcadores reales ("PGA VALORES S.A" → "ESTADOS CONTABLES…" →
"Ejercicio Económico N°7") se emparejan todos.

Cada regla se prueba sola, y `cargo run -p outline --example report -- <store> <jsonl> -v`
recalcula la jerarquía de documentos ya reconstruidos, con `--without <regla>` para medir
qué aporta cada una. Sobre las mismas 15 carpetas, `repeated` saca 994 de 2.955
encabezados (nombres de la empresa arriba de cada hoja, firmas de auditores) y 10 de los 22
documentos usan los 6 niveles. El título se detecta solo en 1: la primera hoja casi nunca
es la portada (carátulas de presentación, legalizaciones) y el nombre de la empresa, que
suele ser el título, también se repite en cada hoja.

## docx

Un docx ya trae su estructura, así que el adaptador entrega el frontend directo, sin
backend. La hoja de `styles.xml` pasa entera al contrato, con cada estilo resuelto: el
formato de cada tramo apila los valores por defecto del documento, la cadena de estilos de
párrafo, el estilo de carácter y el formato directo, con las fuentes del tema. Entran también
las secciones (`sectPr`, con sus encabezados y pies), las listas de `numbering.xml` (con su
formato, delimitador, comienzo y niveles anidados), las notas al pie y al final, los
vínculos, las imágenes de `media/`, las leyendas (estilo `Caption`, pegadas a la tabla o la
figura vecina), las rayas (un párrafo vacío con borde inferior) y las propiedades de
`docProps/core.xml`. El estilo de cada párrafo declara su papel: `Title` y `Subtitle` (Word guarda los
nombres de fábrica en inglés aunque la interfaz esté en otro idioma), "heading N" o un
`outlineLvl`, heredados por `basedOn`. El host la termina solo con `declared`:
un "Título 8" queda en el nivel 6, y un párrafo en negrita sin estilo de título es un
párrafo. El título y el subtítulo salen solo del tramo inicial, como en Pandoc; más abajo,
un párrafo con estilo de título es un párrafo. Las tablas conservan su grilla: `gridSpan` es
`col_span`, `vMerge` es `row_span`, las filas marcadas como cabecera al principio (o la
primera, si `tblLook` lo dice) son `head`, la última es `foot` si `tblLook` lo dice, y cada
celda trae sus bloques (una tabla anidada entra igual), su fondo y su alineación vertical.
La procedencia de cada bloque es su posición en el cuerpo (`Region::Element`).

Los 2 docx del corpus salen con 18 y 5 secciones, 61 y 18 listas, y 137 y 358 estilos, y
cumplen `Document::check`. Lo declarado se respeta aunque el autor lo haya
usado mal: hay notas al pie con estilo "Título 1" y una carátula repetida con estilo de
título, y quedan así.

## Pandoc

El adaptador de Pandoc traduce su AST constructor por constructor. Lo que el v4 deja afuera
a propósito (`Div`, `Span`, `BlockQuote`, `Code`, `Math`, `Cite`) no pierde su texto, que
sigue en el flujo, y solo `RawBlock` y `RawInline` se descartan, porque atan el documento a
un formato. Pandoc no trae apariencia, así que el formato de carácter es el del estilo de
cuerpo, y la hoja tiene un estilo por papel. La traducción completa está en
`crates/adapter-pandoc/src/ast.rs`.

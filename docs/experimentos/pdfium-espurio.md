# pdfium se corrompe con varios hilos de OCR

Rama `exp/paginas-rotas`. Prueba de escala sobre 15 carpetas al azar del corpus completo
(268 PDF, 12 de ellos zips, 1,1 GB; 733 blobs contando los anidados).

## Síntoma

Dos corridas idénticas del engine con `--jobs 8` daban resultados distintos, y casi todos malos.
Aparecían entre 115 y 330 `broken_xref`, en una corrida 9.031 páginas `page_corrupt` y hasta un
`encrypted_without_key` falso, y algunos renders del OCR fallaban con `FormatError`. En cambio,
abriendo los mismos archivos de a uno con la sonda `examples/envenena.rs`, pdfium abre 255 de 256
y el que falla está roto de verdad. Las fallas se acumulaban hacia el final de la corrida y no se
recuperaban, así que pdfium quedaba con el estado interno dañado. Reintentar la apertura (hasta
tres veces) no cambió nada, porque el daño persistía.

## Diagnóstico

Había dos sospechosos: el balance de 126 páginas que declara más páginas de las que pdfium entrega
(el que causaba el pánico arreglado en 9d6abeb), o la concurrencia.

| corrida | page_corrupt | broken_xref | encrypted falso |
| --- | ---: | ---: | ---: |
| 8 hilos, sin el PDF de 126 páginas | 11.692 | 121 | 1 |
| 1 hilo, todo (195 de ~240 documentos, cortada) | 7 | 1 | 0 |

Sacar ese PDF no cambia nada, en cambio con un solo hilo solo quedan los casos reales: las 7
páginas que el balance no entrega y el único archivo roto. El culpable es la concurrencia. Cada
hilo de OCR abría su propia copia del documento (`load_pdf_from_byte_vec`) para renderizar su
página, y aunque la feature `thread_safe` de pdfium-render serializa cada llamada, tener varias
copias del mismo PDF abiertas y renderizándose intercaladas daña a pdfium. Ya había un indicio en
el código: los vínculos se leen con lopdf porque pdfium no los enumera bien con varios documentos
abiertos.

## Arreglo

Los hilos de OCR comparten un único documento abierto (`SharedDoc`, un `Mutex` sobre el
`PdfDocument`), creado por `adapt` antes de repartir las páginas. El render ocurre bajo ese lock;
la conversión a grises y Tesseract, fuera. Así pdfium trabaja como con un solo hilo y lo único
paralelo es el reconocimiento.

| corrida | back.ready | sin dibujar | broken_xref | cuarentena OCR | tiempo |
| --- | ---: | ---: | ---: | ---: | ---: |
| antes, mejor de cuatro | 242 | 9.047 | 115 | 16 | 21 min |
| compartido, corrida 1 | 359 | 7 | 1 | 0 | 65 min |
| compartido, corrida 2 | 359 | 7 | 1 | 0 | 65 min |

Las dos corridas con el arreglo dan salidas idénticas byte a byte (los mismos hashes de `back` y
`normalized` para cada origen). El tiempo sube porque antes la mayoría de los documentos caía en
cuarentena sin procesarse; ahora se leen 18.536 páginas y 7,4 millones de palabras, contra 2–3,5
millones antes. Con un hilo la misma muestra iba a tardar más de tres horas, así que el paralelo
de Tesseract sigue rindiendo aunque el render quede serializado.

## Pendiente

El render serializado puede ser el cuello de botella con muchos hilos. Si hiciera falta más
velocidad, la alternativa es renderizar en el hilo principal y mandar las imágenes a los hilos de
Tesseract por un canal acotado, pero no hay que volver a abrir copias del documento en paralelo.
`PageRenderer` (render.rs) sigue con su caché por instancia; hoy se usa en un solo hilo, y si
alguna vez se paraleliza tiene que compartir el documento de la misma forma.

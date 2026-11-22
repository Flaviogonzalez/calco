# Benchmark: qué cuesta leer y si la lectura empeoró

2026-11-22. Las corridas sobre la CNV están en `../cnv/bench/out`, y las del conjunto sintético
se regeneran con `bench synth` y `bench run`.

## Los conjuntos

El **sintético** son siete PDFs generados con su verdad: uno nativo, uno con glifos sueltos, un
escaneo, dos escaneos girados (uno para cada lado), un escaneo con una capa de OCR previa invisible y un escaneo ruidoso
(100 dpi con 3 % de sal y pimienta). Como se conoce el texto, mide error por carácter e importes
encontrados. Sirvió desde la primera corrida: encontró que las hojas giradas se leían en
desorden ([`experimentos/ocr-vertical.md`](experimentos/ocr-vertical.md)) y que el propio
generador medía mal el ancho de algunas letras.

El **fijo** (`../cnv/bench/cnv-fijo.txt`) son 15 PDFs del corpus real, el más reciente de 15
carpetas elegidas con semilla 2026: 460 páginas, de las que la política CNV manda 148 a OCR. No
tiene verdad, pero cada página guarda su ruta, sus señales y un hash de su texto, de modo que
`bench compare` dice qué páginas cambiaron y en qué dirección: empeora si pierde importes,
léxico o deja de dibujarse; mejora si gana; y si cambia sin una dirección clara, se lista para
mirarla.

La **fresca** (`../cnv/bench/cnv-fresca.txt`, semilla 1122) son otras 15 carpetas que nunca se
miraron. Sirve para ver si algo que se ajustó mirando el fijo también vale afuera.

## La referencia

Un hilo, 300 dpi, `tessdata_best` en español, la política de `examples/cnv`:

| | |
| --- | --- |
| páginas | 460 en 567 s, 0,81 páginas/s |
| página nativa (Keep) | 1 ms de media, 2 ms p95 |
| página con OCR | 3,8 s de media, 8,3 s p95 |
| costo fijo de lanzar Tesseract | 107 ms por llamada |
| memoria máxima | 210 MB |

El OCR es el 97 % del tiempo y todo lo demás junto (abrir, extraer, medir, normalizar,
renderizar) no llega al 3 %. Por eso las optimizaciones que valen la pena son las del OCR, y las
demás no se intentan:

- Normalizar una sola vez por página en vez de tres ya está hecho, pero `normalize` cuesta
  0,2 ms, así que no se nota.
- Tener un Tesseract residente en vez de lanzar un proceso por página ahorraría el costo fijo:
  107 ms contra 3,8 s, menos del 3 %. No justifica atarse a la API en C.

## Lo que se probó en el OCR

Cada variante se corre contra la referencia con `bench compare`, que falla si alguna página
empeora.

**Renderizar a 200 dpi en vez de 300.** En el sintético es 18 % más rápido y los escaneos limpios
dan el mismo texto, pero el ruidoso pasa de 34 % a 76 % de error por carácter. En el fijo es 24 % más rápido
(429 s contra 567 s) y además baja la memoria a 168 MB, pero 40 páginas empeoran y solo 16
mejoran. Se rechaza: el corpus CNV tiene escaneos donde los 300 dpi importan.

**Filtro de mediana antes de leer.** Limpia el ruido de sal y pimienta. En el escaneo ruidoso
gana 9 importes y léxico, y no cambia ninguna otra página, pero aplicado siempre cuesta 8 % más
de tiempo. La versión que entró filtra solo
la imagen que tiene motas: `Gray::speckle` cuenta manchas de hasta 3×3 píxeles rodeadas por un
anillo del otro tono. Las primeras páginas escaneadas del fijo dan como mucho 1e-5 motas por
píxel y el escaneo ruidoso da 1,3e-3, así que el umbral está en 5e-4, a un factor de 50 de cada
lado. Con eso el sintético mejora igual y el tiempo queda en 1,00× la referencia. Es el valor
por defecto del binario (`--denoise auto`), y `explain` muestra las motas de cada página.

**`tessdata_fast` en vez de `tessdata_best`.** Es un modelo de 2,2 MB contra 13,6 MB. En el
sintético es 35 % más rápido y da el mismo texto en los escaneos limpios. En el fijo, cada
página con OCR baja de 3,8 s a 2,3 s y el conjunto tarda 0,66× la referencia. El total es casi
un empate (2.381 importes contra 2.366, el mismo léxico), pero 22 páginas empeoran y 41
mejoran. Se pierden 37 importes en cuatro documentos, hasta 9 en una sola página. Por la regla
de aceptación no entra por defecto: para vender datos, perder importes en páginas puntuales
pesa más que ganarlos en otras. Queda como opción (`sh vendor/fetch-tessdata.sh fast` y
`TESSDATA_PREFIX=vendor/tessdata_fast`) para lo interactivo, donde la latencia importa más que
cada importe. Con la mezcla del fijo, eso bajaría el costo medio de una página de 1,2 s a 0,7 s.

**Hojas giradas en dos lecturas en vez de tres.** La lectura derecha ya dice para qué lado
corre el texto ([`experimentos/ocr-vertical.md`](experimentos/ocr-vertical.md)), así que la hoja
girada baja de ~8,4 s a ~5,7 s en el sintético, con el mismo texto, para los dos sentidos de
giro. En el conjunto fijo las 460 páginas dan el mismo texto que la referencia (la corrida tardó
0,92× la referencia, pero no puedo atribuir esa diferencia al cambio, porque el texto no cambió en
ninguna página).

## La muestra fresca

Las 15 carpetas que nunca se miraron (`cnv-fresca.txt`) suman 446 páginas, de las que solo 44
(10 %) van a OCR, contra 32 % en el conjunto fijo. Se leyeron en 160 s con un hilo, sin fallas.
El costo por ruta se sostiene: una página con OCR cuesta 3,5 s de media, contra 3,8 s en el fijo,
y con los costos por ruta del fijo y la mezcla de la fresca el modelo predice 171 s (7 % de más).
Lo que cambia de una muestra a otra es la mezcla, no el costo por página, y por eso el modelo da
la capacidad según la proporción de OCR.

## Escalado

`bench scaling` corre el conjunto fijo con N hilos en un proceso y con N procesos de un hilo
cada uno. La máquina tiene 8 núcleos físicos (16 lógicos).

| workers | hilos | procesos | memoria con hilos | memoria por proceso |
| --- | --- | --- | --- | --- |
| 1 | 0,83 pág/s | (el mismo) | 210 MB | 210 MB |
| 2 | 1,57 (eficiencia 0,95) | 1,51 (0,91) | 258 MB | 196 MB |
| 4 | 2,82 (0,85) | 2,70 (0,81) | 408 MB | 187 MB |
| 8 | 3,65 (0,55) | 3,68 (0,55) | 625 MB | 182 MB |

Las dos curvas son casi iguales, porque el OCR corre en un proceso de Tesseract aparte y el
lock de pdfium solo cubre lo barato. La primera medición de procesos daba mucho peor (2,04× con
8), pero el problema era el método y no los procesos: `--shard` repartía documentos enteros, y
con 15 documentos de tamaños muy distintos un proceso se quedaba con el más grande mientras los
otros esperaban. Ahora reparte páginas, como el servidor.

Con 8 workers la eficiencia cae a 0,55 en los dos modos. Es la máquina y no el engine: 8
Tesseract a la vez ocupan todos los núcleos físicos, y es probable que el reloj baje del turbo
de un núcleo al de todos (no está medido). La memoria marca la diferencia entre los modos: un
proceso con 8 hilos usa 625 MB, y 8 procesos usan unos 180 MB cada uno, alrededor de 1,5 GB en
total. A cambio, un proceso que se cae no se lleva a los demás, y por eso el servidor usa
procesos.

## Capacidad

`bench model` combina el costo por página de cada ruta con la curva de escalado. Con la mezcla
del conjunto fijo (32 % de páginas con OCR, 3,8 s cada una; el resto, 10 ms):

| núcleos | páginas/hora | horas-núcleo por millón de páginas |
| --- | --- | --- |
| 1 | 2.900 | 342 |
| 8 | 12.900 | 618 |
| 64 | 103.500 | 618 |
| 128 | 207.000 | 618 |

Más allá de 8 se supone la eficiencia medida con 8, porque no hay una máquina más grande donde
medir; en máquinas separadas debería ser al menos esa. Lo que más pesa es la mezcla: con 5 % de
páginas con OCR un núcleo hace 18.000 páginas/hora, con 50 % hace 1.900 y con todo OCR, 945.
Un millón de páginas de la CNV son unas 618 horas-núcleo, o sea cinco horas en una máquina de
128 núcleos.

Para un pedido interactivo, la latencia la manda la página más cara. Con la mezcla medida, un
documento de 100 páginas tarda 123 s con un worker, 32 s con 4, 17 s con 8 y 9,5 s con 16, y ya
no baja más, porque la página más cara del conjunto tarda unos 9 s.

## El servidor contra el modelo

`instant-layer loadtest` manda pedidos concurrentes a `serve` y, con `--report` y `--scaling`,
predice cuánto tendría que tardar esa misma carga. Con 4 workers, 4 clientes y 8 pedidos (seis
documentos del conjunto fijo, 209 páginas, 49 con OCR):

| | |
| --- | --- |
| predicción | 47,5 s |
| medido | 47,0 s (4,45 pág/s) |
| documento entero | p50 23,7 s, p95 37,7 s |
| primera página | p50 1,4 s, p95 3,1 s |

El modelo acierta a menos del 1 %, así que sirve para dimensionar. La prueba también encontró
dos cosas en el servidor:

- Dos subidas simultáneas escribían el mismo archivo temporal (se nombraba por la cantidad de
  documentos antes de registrar el nuevo) y se pisaban. 7 de 8 pedidos fallaban.
- La cola interactiva era FIFO, así que el cuarto pedido esperaba todas las páginas de los tres
  anteriores: la primera página tardaba 12,2 s de mediana. Ahora la primera página de cada
  pedido pasa adelante y el resto sigue en orden. La primera página bajó a 1,4 s y el documento
  entero quedó igual.

Con un lote encolado y los 4 workers ocupados, un pedido interactivo recibió su primera página en
187 ms y terminó sus 22 páginas en 3,3 s: la cola interactiva pasa siempre antes que la de lotes.

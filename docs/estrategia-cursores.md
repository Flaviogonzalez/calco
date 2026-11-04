# Estrategia de cursores: alcance

Estado: propuesta (2026-10-18). Decisiones tomadas: el estilo es un subconjunto de CSS y entra en
el contrato del frontend.

## Por qué

Hoy cada estrategia de Layout propone una lectura entera de la hoja y el juez elige una. Eso
funciona, pero cada combinación nueva (una segmentación, un lector de marcos, un lector de
texto) es otra estrategia de página: `lattice_stream` es exactamente eso hecho a mano, y la
matriz crece multiplicando. Además, una hoja suele necesitar lectores distintos en lugares
distintos (la grilla en un marco, los canales en blanco afuera), y una lectura de página entera
obliga a elegir uno para todo.

La estrategia de cursores baja la matriz de estrategias × juez de la hoja a cada segmento: en
cada pedazo de la hoja, varios cursores proponen qué es y cómo se ve, un juez local elige, y el
padre compone lo que ganó en sus hijos. La combinación correcta sale sola en vez de escribirse.

## Qué es un cursor

Un cursor no es un conjunto de píxeles sino **una pregunta sobre un segmento**, respondida con
evidencia. Hay dos clases:

- **Estructurales**: parten su segmento en hijos con un rol (región, tabla, fila, celda,
  párrafo, título, figura, lista). Son los que hacen el árbol, del segmento más grande al más
  chico: hoja → regiones → marcos y bloques → filas → celdas → tramos.
- **De propiedades**: no parten nada; declaran una propiedad de su nodo (`border-left`,
  `background-color`, `text-align`, `font-weight`…). Son las hojas del árbol de cursores.

Un cursor puede lanzar cursores hijos: el que examina una sección encuentra tinta oscura en los
dos costados y lanza uno por borde; cada uno declara su lado, con grosor y color, y la
procedencia de cada declaración queda registrada.

## Medios

La pregunta es la misma en un PDF vectorial y en un escaneo; cambia con qué se responde. Cada
cursor tiene una implementación por medio:

| Medio | Evidencia |
|---|---|
| vectorial | glifos, trazos y rellenos del PDF (exactos) |
| raster | píxeles de la hoja renderizada, OCR |

Si dos medios responden la misma pregunta, gana el más directo (vectorial antes que raster). El
OCR deja de ser una estrategia aparte: es otro medio para las mismas preguntas.

## El vocabulario: un subconjunto de CSS

Cerrado, para que el contrato no crezca con cada cursor y para que reconstruir en otros formatos
(HTML, DOCX, ODT) sea directo. Solo lo que sirve para leer; lo decorativo queda afuera.

| Grupo | Propiedades |
|---|---|
| Bordes | `border-{top,right,bottom,left}`: estilo (`solid`, `double`, `dotted`, `dashed`), ancho en pt, color |
| Fondo | `background-color` |
| Texto | `font-family`, `font-size` (pt), `font-weight`, `font-style`, `color`, `text-decoration` |
| Párrafo | `text-align`, `text-indent`, `margin-left`, `margin-right`, `margin-top`, `margin-bottom`, `line-height` |
| Tabla | `vertical-align`, `colspan`, `rowspan` (atributos de celda, no CSS, pero mismo trato) |

Valores en las unidades de CSS que corresponda (pt para medidas, `#RRGGBB` para colores).

## Forma en el contrato

Respeta "una sola forma, sin opcionales que bifurquen": el estilo de un nodo no es un struct con
campos opcionales sino una lista de declaraciones, siempre presente (vacía si no hay nada):

```json
{ "property": "border-left", "value": "solid 0.5pt #000000", "cursor": "border@vector", "evidence": ["stroke 12"] }
```

El documento agrupa los conjuntos de declaraciones iguales en estilos con nombre (como hoy
"cuerpo"), y esa es la hoja de estilos del frontend: cada bloque, fila y celda referencia su
estilo por `id`. `cursor` y `evidence` van al backend (procedencia); al frontend llega la hoja de
estilos resuelta. La tabla se mantiene como hoy (grilla con `col` y spans por celda); los bordes
y fondos de celda pasan a ser estilos en vez de campos sueltos (`fill` hoy).

Esto extiende el contrato v4 (sobre el AST de Pandoc): Pandoc no tiene bordes por celda, así que
es una extensión nuestra, con la misma idea que los estilos con nombre que ya sumamos.

## El juez en dos niveles

1. **Estructura**: en cada nodo, entre las particiones que proponen los cursores estructurales,
   con los criterios de hoy recortados al segmento (cobertura, frases, bordes dibujados,
   columnas, prosa, cabecera en el medio, filas colgadas, continuidad, cabecera con valores,
   filas afuera, celdas con varios valores, canales, encaje, rótulos a caballo, filas apiladas,
   partidas y despegadas, simplicidad).
2. **Propiedades**: si dos cursores declaran la misma propiedad con valores distintos, gana la
   evidencia más directa; si es la misma clase de evidencia y no coinciden, la propiedad no se
   declara y queda un hallazgo.

Un empate estructural sin resolver va a cuarentena, como hoy en la hoja.

## Reactividad (acotada)

Muchos errores son de límites de segmento, no de lectura: una tabla partida por el aire entre
secciones, dos tablas fundidas, un total que quedó afuera, una tabla de una fila que necesita las
columnas de la hoja. Un hijo puede pedirle al padre, con eventos explícitos:

| Evento | Cuándo | Criterio que hoy lo mide |
|---|---|---|
| unir con el vecino | sus columnas siguen en el segmento de al lado | `continuity`, `orphans` |
| partir | adentro hay dos cosas | `interior`, `prose`, `dangling` |
| pedir contexto | no alcanza con lo suyo (una tabla de una fila) | — |

Cada evento se acepta solo si baja las faltas, con un tope de iteraciones: el proceso termina
siempre y no oscila.

## Cómo entra al engine

Como una estrategia más del registro (`tree`): el juez de hoja la compara contra las actuales y
la medición dice si gana. Si gana en general, las combinaciones a mano (`lattice_stream`) se
retiran. El debugger visual (`engine debug --visual`) ya dibuja el árbol de segmentos; se le suma
el árbol de cursores con sus declaraciones.

## Fases

1. **Árbol estructural de dos niveles** (regiones → unidades), con los lectores actuales como
   cursores (`lattice`, `stream`, números, texto) y juez local. Medir contra las estrategias de
   página en el subconjunto.
2. **Cursores de propiedades vectoriales**: bordes, fondo y alineación desde trazos y rellenos.
   Declaraciones en el backend, hoja de estilos en el frontend; ampliar el contrato v4 y el
   schema.
3. **Reactividad**: unir y partir; después pedir contexto.
4. **Medio raster**: los mismos cursores sobre píxeles para los escaneos.

## Fuera de alcance (por ahora)

Reactividad entre ramas lejanas, propiedades decorativas (sombras, degradados), posicionamiento
absoluto (el contrato es de flujo, no de página), y gráficos.

## Pendientes conocidos de `stream` (vistos con `--visual`, Galicia págs. 18-20)

- **Un total en negrita tapa los canales angostos**: con 4 renglones no se tolera ningún
  renglón que cruce, y la fila Total, más ancha, ocupa el aire entre importes. Idea: tolerar un
  renglón si lo que cruza son cantidades (dos importes nunca comparten celda).
- **Una etiqueta larga entra en el canal de etiquetas** ("Inversiones en instrumentos de"): el
  primer canal la atraviesa; la etiqueta tendría que acotar el canal, no anularlo.
- **La banda de cabecera queda afuera**: en tablas con cabecera sobre un relleno de color
  ("Cartera de instrumentos… | VR Nivel 1…") y una etiqueta de sección debajo ("Activos"), la
  cabecera sale como encabezados sueltos.
- **Bajas | Resultado** salen como una columna en la lectura ganadora de la pág. 18.
- El OCR convierte a grises suponiendo BGRA, pero pdfium entrega RGBA: intercambia los pesos de
  rojo y azul (`adapter-pdf/src/ocr.rs`).

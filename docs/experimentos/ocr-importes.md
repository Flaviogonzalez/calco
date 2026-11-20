# Importes de OCR con los bordes rotos

**Conclusión: funciona.** Sale de `exp/ocr-vs-nativo`, donde casi todos los importes que el
OCR lee mal con confianza alta resultaron tener los dígitos bien y la puntuación del borde
mal: un paréntesis de cierre perdido en los negativos (`(808.781.131`) o una comilla o una
barra pegadas del borde de la celda (`(52.380.464'`, `13.132.111.467|`).

`normalize` ahora arregla solo la forma, y solo en palabras de OCR con forma de importe (4
dígitos o más, separadores, quizás entre paréntesis): les saca la basura del final y, si
abren paréntesis y no lo cierran, lo cierran.

Medido con el mismo experimento (142 hojas nativas renderizadas y pasadas por OCR):

| | antes | después |
| --- | ---: | ---: |
| importes exactos | 96,48% | **97,80%** |
| importes mal con confianza ≥ 0,8 | 49 (1,38%) | **11 (0,31%)** |
| palabras exactas | 94,32% | 94,40% |

Lo que queda son confusiones reales de dígitos que la forma no puede arreglar: `6` → `0`
(`1.636.183.163` → `1.036.183.163`), un `1` sacado de un borde (`28.837.146` →
`128.837.146`) y separadores cambiados (`96,051` → `96.051`). Para esos hace falta otra
cosa: un segundo motor de OCR que vote, o controles aritméticos (que las sumas cierren),
que ya son de quien consuma el backend.

# Guarda del OSD: no girar lo que está derecho

**Conclusión: funciona. Sobre la muestra nueva, ninguna hoja empeora y el léxico de las
hojas de OCR llega a 0,909, con un 10% más de tiempo.**

## Qué se vio

La validación de `exp/integrado` sobre una muestra nueva (60 PDFs bajados el 2026-11-20 que
ningún experimento había visto, 2.900 hojas, 846 con OCR) dio bien en general: el léxico de
las hojas de OCR pasa de 0,887 a 0,906, se llenan 2 de las 5 hojas vacías y 48 hojas mejoran
0,1 o más. Pero una empeora de 0,95 a 0: la portada de los estados financieros de Mirgor,
que estaba derecha, y el OSD la giró 180° con confianza suficiente. El OCR la leyó cabeza
abajo:

```
"VadOGYZI1Y9SI4 NOISINO? Y1 30 A
SALNAIANAdIÓONI SY YOLIANY SOT 3a
```

Es el mismo defecto que en la primera muestra había girado de más 2 hojas derechas, y su
pariente es el otro pendiente de `exp/ocr-orientacion`: 7 hojas cabeza abajo que el OSD
confunde con 90°.

## El cambio

Subir el umbral de confianza del OSD no alcanza, porque la portada de Mirgor pasa con
confianza alta. En cambio, el OCR sí sabe distinguir una lectura buena de una mala: una
hoja leída girada da basura con confianza baja (ver `ocr-vs-nativo.md`, por encima de 0,9
el 99% de las palabras es exacto). Entonces, **solo cuando el OSD pide girar**, se lee
también la hoja sin girar y, si pidió un cuarto de vuelta, cabeza abajo, y gana la lectura
con más caracteres alfanuméricos en palabras de confianza 0,85 o más
(`confident_chars` en `passes/tesseract.rs`). Las hojas que el OSD deja derechas, que son
la gran mayoría, se leen una sola vez como antes. El modelo del linaje pasa a llevar
`+osd-guarda`.

## Medición

Las tres corridas sobre los mismos 60 PDFs nuevos (2.900 hojas), comparadas con
`cargo run --release -p lab --example comparar`, con el léxico de las hojas nativas:

| corrida | hojas vacías | léxico | léxico en OCR | mejoran / empeoran contra el base | tiempo |
| --- | ---: | ---: | ---: | ---: | ---: |
| `backend` | 5 | 0,9586 | 0,8874 | — | 14 min |
| `exp/integrado` | 3 | 0,9644 | 0,9062 | 48 / 1 | 17 min |
| con la guarda | 3 | **0,9653** | **0,9091** | **55 / 0** | 18,6 min |

Contra el integrado, la guarda mejora 8 hojas y no empeora ninguna. La portada de Mirgor
vuelve a leerse derecha (`Mirgor / SOCIEDAD ANÓNIMA, COMERCIAL, INDUSTRIAL, …`). El costo
extra es solo el de las hojas que el OSD marca para girar, que se leen dos o tres veces.

El tiempo del integrado contra el base (+20%) es casi todo el OSD, que corre en cada hoja
de OCR. Si molesta, se puede saltar el OSD en las hojas más altas que anchas con la
primera lectura de confianza alta, pero no lo medí.

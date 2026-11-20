# Escaneos girados: el OCR los leía como basura

**Conclusión: es el defecto más grande que se encontró, y el arreglo funciona.** El 18% de
las hojas con OCR de la muestra (46 de 255) son escaneos de costado o cabeza abajo,
típicamente tablas apaisadas. Tesseract con `--psm 3` no detecta la orientación y las lee
como basura (`1830.L e o OTUOUILIJE, SECOS £9STL86T (9€9"s0F'S)`), con una confianza que
no siempre lo delata. Como el OCR cubre cerca del 20% de las hojas del corpus, del orden
del 3–4% de todas las hojas salían ilegibles. El spike ya había contado 274 hojas así en
el corpus anterior.

## Medición

`examples/ocr_orientacion.rs` toma una de cada dos hojas con OCR de la muestra (255),
renderiza la imagen y compara tres lecturas por la proporción de palabras que están en el
léxico de las hojas nativas:

| lectura | léxico |
| --- | ---: |
| actual (sin girar) | 0,844 |
| girando según el OSD de Tesseract (`--psm 0`) | **0,927** |
| la mejor de las cuatro rotaciones (control, 4 veces el costo) | 0,930 |

De las 46 hojas giradas (otra rotación sube la proporción en 0,2 o más), 39 están a 90° y
7 cabeza abajo. El OSD acierta 39, gira de más 2 hojas derechas y siempre responde. Las 7
que erra son de las que están cabeza abajo: el OSD dice 90° con confianza alta y la mejor
es 180°. Antes del arreglo esas hojas eran basura de todos modos.

## El arreglo (en esta rama)

`TesseractConfig::read_oriented` corre primero el OSD. Si dice que hay que girar, con
confianza de 2 o más, lee la imagen derecha y lleva cada palabra a las coordenadas de la
hoja con su ángulo (270 para el texto que sube, 180 cabeza abajo, 90 para el que baja),
igual que un texto girado del PDF. Así `normalize` las agrupa en su marco de lectura sin
saber que vinieron del OCR. El OSD usa `osd.traineddata`: se busca en la carpeta del modelo
y en la de Tesseract, y si no está, todo sigue como antes. El modelo del linaje lleva
`+osd` para distinguir las corridas.

Lo probé de punta a punta sobre el balance de MAV (30529177875), con 12 hojas escaneadas.
La hoja 3, que antes era ilegible, ahora sale así:

```
MERCADO ARGENTINO DE VALORES SOCIEDAD ANÓNIMA
ESTADO DE SITUACIÓN FINANCIERA CONSOLIDADO
Efectivo y equivalentes (Nota 4.a) 7.372.973 2.791.869 Cuentas por pagar (Nota 4.9) 1.431.561 1.447.680
Otros activos financieros (Nota 4.b) 99.634.370 122.801.390 Remuneraciones y cargas
```

Quedaron 477 líneas con ángulo 270 y 1.825 con ángulo 0.

## Pendiente

Quedan dos cosas por hacer. Una es resolver los casos cabeza abajo que el OSD confunde con
90°: después de leer, si la proporción de palabras con confianza alta es baja, probar
180°. La otra es medir el costo del OSD sobre el corpus completo (es una pasada liviana, y
el OCR de verdad no se repite salvo en las hojas giradas) y calibrar el umbral de 2 con las
dos hojas derechas que hoy gira de más.

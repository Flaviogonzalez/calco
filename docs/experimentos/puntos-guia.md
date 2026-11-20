# Puntos guía que el OCR lee como letras

**Conclusión: funciona, con un efecto chico y limpio.** En los escaneos, Tesseract lee los
puntos guía de índices y tablas como letras (`EFECTIVO..................e.eeeeemeene`). El
censo los encontró al lado de los rótulos, que es justo donde más molestan.

Ahora `normalize` corta esas palabras: en una palabra **de OCR**, desde la primera corrida
de 4 o más puntos, si lo que sigue es solo relleno (puntos y las letras que Tesseract
inventa ahí), se queda el rótulo y la caja se recorta en proporción. Si la palabra era toda
guía, se descarta. El texto nativo no se toca, porque ahí los puntos son texto de verdad.
Tampoco se toca un importe pegado a la guía (`Total....1.234.567`).

En la muestra (178 mil palabras de OCR) se recortan 17 palabras y se descartan 11, y
ninguno de los ejemplos revisados es un falso positivo:

```
FISCALIZADORA................eemme..          → FISCALIZADORA
CONTABLES................e.1eeieedenieneeene  → CONTABLES
FISCALES..................eeeesrerrerrerreere → FISCALES
```

`cargo run --release -p normalize --example guia -- <store> ready.jsonl` lo mide sobre una
corrida.

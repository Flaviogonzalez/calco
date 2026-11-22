# Experimentos sobre el backend

Cada experimento vive en su rama `exp/<nombre>`, que sale de `exp/lab` (el arnés: crate
`lab`, con utilidades para leer una corrida del engine y modelos chicos sin dependencias).
El código está en `crates/lab/examples/<nombre>.rs` y la conclusión, en
`docs/experimentos/<nombre>.md` de esa rama.

La muestra común son 62 PDFs del corpus CNV (uno de cada seis CUIT, del lote original del
2026-10-01), procesados con `engine run` a un store aparte:

```sh
engine --store <store> --jobs 8 run <carpeta-muestra> > ready.jsonl
cargo run --release -p lab --example <nombre> -- <store> ready.jsonl
```

Desde el rework del 2026-11-22 el arnés `lab` quedó en el tag `pre-rework`, y los experimentos
nuevos se miden con `instant-layer bench` contra los conjuntos de [`../benchmark.md`](../benchmark.md):
el sintético con verdad y el fijo del corpus, con `bench compare` como juez. El primero de esa
etapa es [`ocr-vertical.md`](ocr-vertical.md).

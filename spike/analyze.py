"""Resume out/census-*.jsonl: generadores, revisiones, firmas, etiquetado y patrones."""

import json
import re
from collections import Counter
from pathlib import Path

OUT = Path(__file__).parent / "out"
pdfs = [json.loads(l) for l in open(OUT / "census-pdfs.jsonl", encoding="utf8")]
pages = [json.loads(l) for l in open(OUT / "census-pages.jsonl", encoding="utf8")]


def family(p):
    s = " ".join(filter(None, [p["producer"], p["creator"]])).lower()
    rules = [
        ("ilovepdf", "iLovePDF"),
        ("print to pdf", "Microsoft Print to PDF"),
        ("pdfmaker", "Word (PDFMaker)"),
        ("word", "Microsoft Word"),
        ("excel", "Microsoft Excel"),
        ("itext", "iText"),
        ("ghostscript", "Ghostscript"),
        ("distiller", "Acrobat Distiller"),
        ("pdf24", "PDF24"),
        ("scan", "Escáner"),
        ("hp ", "Escáner"),
        ("canon", "Escáner"),
        ("adobe pdf library", "Adobe PDF Library"),
        ("acrobat", "Acrobat"),
        ("libreoffice", "LibreOffice"),
        ("quartz", "macOS Quartz"),
    ]
    for k, v in rules:
        if k in s:
            return v
    return "otro: " + (p["producer"] or "") if s else "sin Producer"


ok = [p for p in pdfs if not p["error"]]
print(f"PDFs: {len(pdfs)}  (con error al abrir: {len(pdfs) - len(ok)})  páginas: {len(pages)}")
for p in pdfs:
    if p["error"]:
        print("  error:", p["path"], p["error"])

print("\nGenerador (Producer + Creator leídos por pdfium):")
fam = Counter(family(p) for p in ok)
tag = Counter(family(p) for p in ok if p["tagged"])
for f, n in fam.most_common():
    print(f"  {n:4}  {f:40} etiquetados {tag[f]}")

lin = sum(p["linearized"] for p in ok)
# Un PDF linealizado trae 2 %%EOF sin tener revisiones incrementales.
incr = [p for p in ok if p["eofs"] - (1 if p["linearized"] else 0) > 1]
print(f"\nCon >1 %%EOF: {sum(p['eofs'] > 1 for p in ok)}   linealizados: {lin}   revisiones incrementales reales: {len(incr)}")
print(f"Con firma digital (pdfium): {sum(p['signatures'] > 0 for p in ok)}")
print(f"Etiquetados (StructTreeRoot): {sum(p['tagged'] for p in ok)}")

print("\nPatrones por página (umbrales provisorios):")
pat = Counter(x for pg in pages for x in pg["patterns"])
clean = sum(1 for pg in pages if not pg["patterns"])
print(f"  {clean:6}  sin patrón")
for k, n in pat.most_common():
    docs = len({pg["path"] for pg in pages if k in pg["patterns"]})
    print(f"  {n:6}  {k:28} en {docs} PDFs")
combos = Counter(tuple(pg["patterns"]) for pg in pages if len(pg["patterns"]) > 1)
for c, n in combos.most_common(5):
    print(f"  {n:6}  combinación {'+'.join(c)}")

print("\nDistribución de chars/objeto (páginas con ≥50 chars):")
cpo = sorted(pg["chars_per_object"] for pg in pages if pg["chars"] >= 50)
for q in (0.01, 0.05, 0.25, 0.5, 0.75, 0.95):
    print(f"  p{int(q * 100):<3} {cpo[int(q * (len(cpo) - 1))]:.2f}")

print("\nPatrón por generador (% de páginas):")
by_path = {p["path"]: family(p) for p in ok}
tot = Counter(by_path[pg["path"]] for pg in pages)
for f, _ in fam.most_common(8):
    c = Counter(x for pg in pages if by_path[pg["path"]] == f for x in pg["patterns"])
    cells = "  ".join(f"{k} {100 * v / tot[f]:.0f}%" for k, v in c.most_common())
    print(f"  {f:28} {tot[f]:6} págs  {cells}")

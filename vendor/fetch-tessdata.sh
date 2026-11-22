#!/bin/sh
# Baja el modelo de Tesseract en castellano a vendor/tessdata (tessdata_best, el que se usa por
# defecto). Con `fast` baja además tessdata_fast a vendor/tessdata_fast: 40 % menos de tiempo por
# página con OCR, pero pierde importes en algunas páginas (docs/benchmark.md). Se usa con
# TESSDATA_PREFIX=vendor/tessdata_fast.
set -e
cd "$(dirname "$0")"
mkdir -p tessdata
curl -sL -o tessdata/spa.traineddata https://github.com/tesseract-ocr/tessdata_best/raw/main/spa.traineddata
ls -l tessdata/spa.traineddata
if [ "$1" = "fast" ]; then
  mkdir -p tessdata_fast
  curl -sL -o tessdata_fast/spa.traineddata https://github.com/tesseract-ocr/tessdata_fast/raw/main/spa.traineddata
  ls -l tessdata_fast/spa.traineddata
fi

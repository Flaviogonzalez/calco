#!/bin/sh
# Baja el modelo de Tesseract en castellano (tessdata_best) a vendor/tessdata.
set -e
cd "$(dirname "$0")"
mkdir -p tessdata
curl -sL -o tessdata/spa.traineddata https://github.com/tesseract-ocr/tessdata_best/raw/main/spa.traineddata
ls -l tessdata/spa.traineddata

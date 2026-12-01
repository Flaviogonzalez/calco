#!/bin/sh
set -e
cd "$(dirname "$0")"
langs="${*:-eng}"
fast=""
case " $langs " in *" fast "*) fast=1; langs=$(echo "$langs" | sed 's/\bfast\b//g');; esac
mkdir -p tessdata
for l in $langs osd; do
  curl -sL -o "tessdata/$l.traineddata" "https://github.com/tesseract-ocr/tessdata_best/raw/main/$l.traineddata"
  ls -l "tessdata/$l.traineddata"
done
if [ -n "$fast" ]; then
  mkdir -p tessdata_fast
  for l in $langs; do
    curl -sL -o "tessdata_fast/$l.traineddata" "https://github.com/tesseract-ocr/tessdata_fast/raw/main/$l.traineddata"
    ls -l "tessdata_fast/$l.traineddata"
  done
fi

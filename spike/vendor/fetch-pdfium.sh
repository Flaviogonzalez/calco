#!/bin/sh
# Baja los binarios precompilados de pdfium (bblanchon/pdfium-binaries) a spike/vendor/pdfium.
set -e
cd "$(dirname "$0")"
mkdir -p pdfium
curl -sL https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-win-x64.tgz | tar -xz -C pdfium
cat pdfium/VERSION

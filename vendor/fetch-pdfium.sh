#!/bin/sh
set -e
cd "$(dirname "$0")"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target=linux-x64 ;;
  Linux-aarch64) target=linux-arm64 ;;
  Darwin-arm64) target=mac-arm64 ;;
  Darwin-x86_64) target=mac-x64 ;;
  MINGW*|MSYS*|CYGWIN*) target=win-x64 ;;
  *) echo "unsupported platform: $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
mkdir -p pdfium
curl -sL "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-$target.tgz" | tar -xz -C pdfium
cat pdfium/VERSION

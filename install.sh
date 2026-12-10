#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
if ! command -v pacman >/dev/null; then echo 'Instalador para Arch/CachyOS. Em outras distros, instale Node.js 22+, Python, FFmpeg e Chrome.'; else sudo pacman -S --needed nodejs npm python ffmpeg; fi
node -e 'const [a,b]=process.versions.node.split(".").map(Number);if(a<22||(a===22&&b<13)){console.error("Node.js >=22.13 necessário");process.exit(1)}'
python3 -m venv .venv
.venv/bin/python -m pip install --upgrade pip
.venv/bin/python -m pip install --upgrade yt-dlp yt-dlp-threads
PUPPETEER_SKIP_DOWNLOAD=true npm install --no-audit --no-fund
npm test
if ! command -v google-chrome-stable >/dev/null && ! command -v google-chrome >/dev/null && [[ ! -x /opt/google/chrome/chrome ]]; then
  echo 'Para envio de vídeo, instale Google Chrome (AUR: google-chrome, por exemplo via yay -S google-chrome ou paru -S google-chrome). Chromium pode funcionar, mas não é garantido.'
fi
printf '\nInstalação concluída. Execute ./start.sh e abra http://127.0.0.1:8765\n'

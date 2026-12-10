#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
case "${1:-}" in
 --baileys) export HVR_BACKEND=baileys;;
 --chromium) export HVR_BACKEND=chromium;;
 '') ;;
 *) echo 'Uso: ./start.sh [--chromium|--baileys]'; exit 1;;
esac
exec node src/main.js

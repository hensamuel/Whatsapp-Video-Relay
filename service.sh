#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
ROOT=$(pwd -P)
case "$ROOT" in *\"*|*\\*|*%*|*$'\n'*) echo 'Caminho incompatível com este instalador de serviço'; exit 1;; esac
UNIT="$HOME/.config/systemd/user/hs-video-relay.service"
case "${1:-install}" in
 install) MODE="${2:---chromium}"; case "$MODE" in --chromium|--baileys) ;; *) echo 'Modo inválido'; exit 1;; esac
 mkdir -p "$(dirname "$UNIT")"; cat > "$UNIT" <<UNITFILE
[Unit]
Description=WhatsApp Video Relay
After=network-online.target
[Service]
Type=simple
WorkingDirectory="$ROOT"
ExecStart="$ROOT/start.sh" $MODE
Restart=on-failure
RestartSec=10
UMask=0077
[Install]
WantedBy=default.target
UNITFILE
 systemctl --user daemon-reload; systemctl --user enable hs-video-relay.service; systemctl --user restart hs-video-relay.service;;
 remove) systemctl --user disable --now hs-video-relay.service || true; rm -f "$UNIT"; systemctl --user daemon-reload;;
 *) echo 'Uso: ./service.sh install [--chromium|--baileys]|remove'; exit 1;;
esac

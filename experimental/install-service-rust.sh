#!/usr/bin/env bash
set -euo pipefail
umask 077
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
[[ -x "$root/experimental/rust/target/release/wvr-rust" ]] || { echo 'Compile o Rust em release primeiro.' >&2; exit 1; }
mkdir -p "$HOME/.config/systemd/user"
# Evita duas instâncias usando o mesmo painel.
if systemctl --user is-active --quiet hs-video-relay.service; then
  echo 'Pare o serviço antigo: systemctl --user disable --now hs-video-relay.service' >&2
  exit 1
fi
cat > "$HOME/.config/systemd/user/wvr-rust.service" <<EOF
[Unit]
Description=WhatsApp Video Relay (Rust)
[Service]
Type=simple
ExecStart="$root/experimental/run-rust.sh"
Restart=always
RestartSec=10
UMask=0077
[Install]
WantedBy=default.target
EOF
systemctl --user daemon-reload
systemctl --user enable --now wvr-rust.service

#!/usr/bin/env bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/rust"
export WVR_MEDIA_SCRIPT="$(realpath ../shared/media.sh)"
if [[ -z ${WVR_YTDLP:-} && -x ../../.venv/bin/yt-dlp ]] && ../../.venv/bin/yt-dlp --version >/dev/null 2>&1; then export WVR_YTDLP="$(realpath ../../.venv/bin/yt-dlp)"; fi
for tool in "${WVR_YTDLP:-yt-dlp}" ffmpeg ffprobe timeout; do command -v "$tool" >/dev/null || { echo "Dependência ausente: $tool" >&2; exit 1; }; done
exec ./target/release/wvr-rust

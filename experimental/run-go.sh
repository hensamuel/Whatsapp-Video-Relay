#!/usr/bin/env bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/go"
export WVR_MEDIA_SCRIPT="$(realpath ../shared/media.sh)"
if [[ -z ${WVR_YTDLP:-} && -x ../../.venv/bin/yt-dlp ]]; then export WVR_YTDLP="$(realpath ../../.venv/bin/yt-dlp)"; fi
export GOMAXPROCS=${GOMAXPROCS:-2}
exec ./wvr-go

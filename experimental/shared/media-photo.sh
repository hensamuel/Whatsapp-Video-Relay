#!/usr/bin/env bash
# Fallback exclusivamente para posts de imagem. 20 = imagem sem vídeo utilizável.
set -euo pipefail
umask 077
url=$1
dir=$2
cd -- "$dir"
gallery=${WVR_GALLERY_DL:-gallery-dl}
if [[ -x "$(dirname -- "${WVR_YTDLP:-/nonexistent/yt-dlp}")/gallery-dl" ]]; then
  gallery="$(dirname -- "$WVR_YTDLP")/gallery-dl"
fi
# Só posts individuais; nunca baixar um perfil inteiro.
case "$url" in
  *instagram.com/p/*|*instagram.com/reel/*|*instagr.am/p/*|*tiktok.com/*/photo/*|*tiktok.com/*/video/*|*vm.tiktok.com/*|*vt.tiktok.com/*|*facebook.com/*|*fb.watch/*|*threads.net/*/post/*|*threads.com/*/post/*) ;;
  *) exit 1 ;;
esac
photo=0
case "$url" in *tiktok.com/*/photo/*) photo=1;; esac
if [[ -f download.log ]] && grep -Eiq 'image.only|photo.only|only images|image post|photo post' download.log; then photo=1; fi
# No video formats alone is ambiguous except for an Instagram /p/ post;
# keep a distinct probable-image classification instead of hiding reel failures.
if [[ "$url" == *instagram.com/p/* ]] && [[ -f download.log ]] && grep -qi 'No video formats found' download.log; then photo=1; fi
mkdir -p gallery
if command -v "$gallery" >/dev/null; then
  args=(--config-ignore --no-input --no-mtime --range 1-30 -D "$dir/gallery" -o extractor.instagram.audio=true -o extractor.instagram.previews=false -o extractor.tiktok.audio=true -o extractor.tiktok.covers=false -o downloader.filesize-max=50M)
  timeout 180 "$gallery" "${args[@]}" -- "$url" >/dev/null 2>&1 || true
  if [[ ${WVR_COOKIES_FIREFOX:-0} == 1 ]] && ! find gallery -type f -print -quit | grep -q .; then
    timeout 180 "$gallery" "${args[@]}" --cookies-from-browser firefox -- "$url" >/dev/null 2>&1 || true
  fi
fi
image=''
audio=''
while IFS= read -r -d '' f; do
  case "${f,,}" in
    *.jpg|*.jpeg|*.png|*.webp|*.avif)
      if [[ -z $image ]] && timeout 15 ffprobe -v error -select_streams v:0 -show_entries stream=width -of csv=p=0 "$f" | grep -Eq '^[1-9][0-9]*$'; then image=$f;photo=1;fi;;
    *.mp3|*.m4a|*.aac|*.ogg|*.opus|*.wav|*.mp4)
      if [[ -z $audio ]] && timeout 15 ffprobe -v error -select_streams a:0 -show_entries stream=codec_name -of csv=p=0 "$f" | grep -q . && ! timeout 15 ffprobe -v error -select_streams V:0 -show_entries stream=codec_name -of csv=p=0 "$f" | grep -q .; then audio=$f;fi;;
  esac
done < <(find gallery -type f -print0 | sort -zV)
# yt-dlp may have downloaded an audio-only container before failing conversion.
if [[ -z $audio ]]; then
  shopt -s nullglob
  for f in source.*; do
    [[ -f $f ]] || continue
    if timeout 15 ffprobe -v error -select_streams a:0 -show_entries stream=codec_name -of csv=p=0 "$f" | grep -q . && ! timeout 15 ffprobe -v error -select_streams V:0 -show_entries stream=codec_name -of csv=p=0 "$f" | grep -q .; then audio=$f;break;fi
  done
fi
[[ $photo == 1 ]] || exit 1
[[ -n $image && -n $audio ]] || exit 20
rm -f video.mp4
duration=$(timeout 15 ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$audio" || true)
kb=$(awk -v d="$duration" 'BEGIN{if(d<=0||d>3600)exit 1;b=int(15*1024*1024*8*.85/d/1000)-96;if(b<100)exit 1;print(b>1200?1200:b)}') || exit 20
if timeout 300 ffmpeg -nostdin -hide_banner -loglevel error -y -loop 1 -framerate 12 -i "$image" -i "$audio" -map 0:v:0 -map 1:a:0 -vf "scale=w='min(iw,720)':h='min(ih,1280)':force_original_aspect_ratio=decrease:force_divisible_by=2" -c:v libx264 -threads 2 -preset veryfast -pix_fmt yuv420p -b:v "${kb}k" -c:a aac -b:a 96k -shortest -t "$duration" -movflags +faststart video.mp4 && [[ -s video.mp4 ]] && [[ $(stat -c %s video.mp4) -le 15728640 ]]; then exit 0;fi
rm -f video.mp4
exit 20

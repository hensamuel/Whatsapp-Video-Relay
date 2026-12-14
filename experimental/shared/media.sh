#!/usr/bin/env bash
set -euo pipefail
umask 077
# O chamador valida a plataforma e cria o diretório privado.
url=$1
dir=$2
cd -- "$dir"
yt=${WVR_YTDLP:-yt-dlp}
args=(--ignore-config --no-playlist --no-progress --no-warnings --socket-timeout 25 --retries 2 --max-filesize 300M -f 'bv*[height<=1080]+ba/b[height<=1080]/b' --merge-output-format mp4 -o 'source.%(ext)s')
printf download > stage
if ! timeout 240 "$yt" "${args[@]}" -- "$url" >/dev/null 2>download.log; then
  [[ ${WVR_COOKIES_FIREFOX:-0} == 1 ]] || exit 1
  printf cookies > stage
  rm -f -- source.*
  timeout 240 "$yt" "${args[@]}" --cookies-from-browser firefox -- "$url" >/dev/null 2>>download.log
fi
printf probe > stage
shopt -s nullglob
files=(source.mp4 source.mkv source.webm source.mov source.m4v source.ts source.avi)
inputs=()
for f in "${files[@]}"; do [[ ! -f "$f" ]] || inputs+=("$f"); done
[[ ${#inputs[@]} == 1 ]]
input=${inputs[0]}
duration=$(timeout 30 ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$input")
awk -v d="$duration" 'BEGIN{if(d<=0||d>3600)exit 1}'
printf convert > stage
# Remux evita recodificação quando os streams já são compatíveis.
if [[ $(stat -c %s "$input") -le 15728640 ]]; then
  v=$(timeout 30 ffprobe -v error -select_streams V:0 -show_entries stream=codec_name,pix_fmt,width,height -of csv=p=0 "$input")
  a=$(timeout 30 ffprobe -v error -select_streams a:0 -show_entries stream=codec_name -of csv=p=0 "$input")
  IFS=, read -r codec width height pix <<< "$v"
  if [[ $codec == h264 && $pix == yuv420p && $width =~ ^[0-9]+$ && $height =~ ^[0-9]+$ && ( -z $a || $a == aac ) ]] && (( width>0 && height>0 && width<=720 && height<=1280 && width%2==0 && height%2==0 )); then
    if timeout 120 ffmpeg -nostdin -hide_banner -loglevel error -y -i "$input" -map 0:V:0 -map '0:a:0?' -c copy -movflags +faststart video.mp4 && [[ -s video.mp4 ]] && [[ $(stat -c %s video.mp4) -le 15728640 ]]; then exit 0; fi
    rm -f video.mp4
  fi
fi
# Conserva margem para áudio e contêiner.
kb=$(awk -v d="$duration" 'BEGIN{if(d<=0||d>3600)exit 1; b=int(15*1024*1024*8*.85/d/1000)-96; if(b<100)exit 1; print (b>2400?2400:b)}')
for attempt in 1 2 3; do
  timeout 600 ffmpeg -nostdin -hide_banner -loglevel error -y -threads 4 -i "$input" -map 0:V:0 -map '0:a:0?' -filter_threads 2 -vf "scale=w='min(iw,720)':h='min(ih,1280)':force_original_aspect_ratio=decrease:force_divisible_by=2" -c:v libx264 -threads 4 -preset veryfast -pix_fmt yuv420p -b:v "${kb}k" -c:a aac -b:a 96k -movflags +faststart video.mp4
  [[ -s video.mp4 ]] && [[ $(stat -c %s video.mp4) -le 15728640 ]] && exit 0
  kb=$((kb*3/4))
  (( kb >= 100 )) || break
done
exit 1

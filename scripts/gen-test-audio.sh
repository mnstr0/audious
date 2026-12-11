#!/usr/bin/env bash
# Generate short test files in every supported format/resolution into ./test-audio (git-ignored).
set -euo pipefail
OUT="${1:-test-audio}"
DUR="${DUR:-5}"
mkdir -p "$OUT"
cd "$OUT"

# Quiet stereo sweep (-12 dBFS) so accidental playback isn't loud. It fades in over 20 ms:
# an abrupt start makes some AAC encoders (ffmpeg 6.1's) overshoot well past -12 dBFS.
src() { echo "aevalsrc=0.25*sin(2*PI*(200+400*t)*t)|0.25*sin(2*PI*(300+300*t)*t):s=$1:d=$DUR,afade=t=in:d=0.02"; }
ff() { ffmpeg -hide_banner -loglevel error -y -f lavfi -i "$(src "$1")" "${@:2}"; }

# Lossless, hi-res
ff 44100  -c:a pcm_s16le                                          wav_16_44k.wav
ff 96000  -c:a pcm_s24le                                          wav_24_96k.wav
ff 192000 -c:a pcm_s24le                                          wav_24_192k.wav
ff 192000 -c:a pcm_f32le                                          wav_f32_192k.wav
ff 44100  -c:a flac -sample_fmt s16                               flac_16_44k.flac
ff 96000  -c:a flac -sample_fmt s32 -bits_per_raw_sample 24       flac_24_96k.flac
ff 192000 -c:a flac -sample_fmt s32 -bits_per_raw_sample 24       flac_24_192k.flac
ff 192000 -c:a pcm_s24be                                          aiff_24_192k.aiff
ff 96000  -c:a alac -sample_fmt s32p                              alac_24_96k.m4a
ff 192000 -c:a alac -sample_fmt s32p                              alac_24_192k.m4a
ff 96000  -c:a pcm_s24le                                          mkv_24_96k.mka
ff 48000  -c:a pcm_s16le                                          caf_16_48k.caf

# Lossy
ff 44100  -c:a libmp3lame -b:a 320k                               mp3_320_44k.mp3
ff 48000  -c:a libvorbis  -q:a 6                                  vorbis_48k.ogg
ff 48000  -c:a libopus    -b:a 160k                               opus_48k.opus
ff 44100  -c:a aac        -b:a 256k                               aac_44k.m4a
ff 44100  -c:a aac        -b:a 256k                               aac_adts_44k.aac

# Mono
ff 44100  -c:a flac -ac 1                                         flac_mono_44k.flac

ls -1

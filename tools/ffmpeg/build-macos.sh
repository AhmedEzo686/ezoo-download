#!/usr/bin/env bash
# Builds Ezoo Download's own small ffmpeg for macOS: the same ffmpeg as
# build.sh makes for Windows (same parts enabled, same LGPL build with LAME
# and OpenH264, linked statically into it), built on a Mac for that Mac's
# kind (Apple silicon or Intel). Only macOS's own system libraries are
# linked dynamically (a fully static program is not possible on macOS).
#
#   tools/ffmpeg/build-macos.sh <ffmpeg source dir> <lame source dir> <openh264 source dir> <out dir>
#
# Needs the Xcode command line tools and pkg-config on PATH. Runs on macOS 11
# and newer.
set -euo pipefail
FF_SRC=$(cd "$1" && pwd); LAME_SRC=$(cd "$2" && pwd); H264_SRC=$(cd "$3" && pwd)
mkdir -p "$4"; OUT=$(cd "$4" && pwd)
case "$(uname -m)" in
  arm64) FF_ARCH=aarch64; H264_ARCH=arm64 ;;
  *) FF_ARCH=x86_64; H264_ARCH=x86_64 ;;
esac
JOBS=$(sysctl -n hw.ncpu 2>/dev/null || echo 4)
WORK=$(mktemp -d)
PREFIX="$WORK/prefix"
mkdir -p "$PREFIX"
export MACOSX_DEPLOYMENT_TARGET=11.0
export CC=clang CXX=clang++
export CFLAGS="-O2 -fno-strict-aliasing -mmacosx-version-min=11.0"
export CXXFLAGS="-O2 -mmacosx-version-min=11.0"
export LDFLAGS="-mmacosx-version-min=11.0"

echo "== LAME"
cp -r "$LAME_SRC" "$WORK/lame"
cd "$WORK/lame"
./configure --prefix="$PREFIX" --enable-static --disable-shared \
  --disable-frontend --disable-decoder --disable-gtktest --enable-nasm=no >/dev/null
make -j"$JOBS" >/dev/null 2>&1
make install >/dev/null

echo "== OpenH264"
cp -r "$H264_SRC" "$WORK/openh264"
cd "$WORK/openh264"
make -j"$JOBS" OS=darwin ARCH=$H264_ARCH CC="$CC" CXX="$CXX" \
  CFLAGS_OPT="-O2" PREFIX="$PREFIX" install-static >/dev/null 2>&1 || { echo "OpenH264 failed"; exit 1; }

echo "== ffmpeg"
# only our own libraries (OpenH264) are found, never the build computer's
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig" PKG_CONFIG_PATH=""
mkdir -p "$WORK/ff" && cd "$WORK/ff"
"$FF_SRC/configure" \
  --prefix="$PREFIX" --arch=$FF_ARCH --cc="$CC" --cxx="$CXX" \
  --pkg-config=pkg-config --pkg-config-flags=--static \
  --extra-cflags="-I$PREFIX/include -mmacosx-version-min=11.0" \
  --extra-ldflags="-L$PREFIX/lib -mmacosx-version-min=11.0" \
  --extra-libs="-lc++" \
  --disable-everything --disable-autodetect --disable-doc \
  --disable-ffplay --disable-ffprobe --disable-debug \
  --disable-avdevice --disable-hwaccels --disable-iconv --disable-zlib --disable-bzlib --disable-lzma \
  --enable-static --disable-shared --enable-version3 \
  --enable-libmp3lame --enable-libopenh264 \
  --enable-network --enable-protocol=file,subfile,pipe,http,tcp \
  --enable-demuxer=mov,matroska,mpegts,aac,mp3,ogg,flac,wav,ac3,eac3,webvtt,srt \
  --enable-muxer=mp4,ipod,mov,matroska,webm,mp3,mpegts,adts,ogg,opus \
  --enable-decoder=aac,aac_latm,opus,vorbis,mp3,mp3float,flac,ac3,eac3,pcm_s16le,pcm_s24le,pcm_f32le,alac,h264,hevc,vp8,vp9,mpeg4 \
  --enable-encoder=libmp3lame,libopenh264,aac \
  --enable-parser=h264,hevc,av1,vp8,vp9,aac,aac_latm,opus,vorbis,mpegaudio,flac,ac3 \
  --enable-bsf=aac_adtstoasc,h264_mp4toannexb,hevc_mp4toannexb,extract_extradata,vp9_superframe,av1_frame_merge,av1_frame_split,dump_extradata,setts \
  --enable-filter=aresample,aformat,anull,null,format,abuffer,abuffersink,buffer,buffersink,atrim,trim,volume,scale,setpts,asetpts \
  --enable-swresample --enable-swscale >"$WORK/configure.log" || { tail -40 "$WORK/configure.log"; exit 1; }
make -j"$JOBS" ffmpeg >"$WORK/make.log" 2>&1 || { tail -40 "$WORK/make.log"; exit 1; }
strip -o "$OUT/ffmpeg" ffmpeg
cp "$FF_SRC/COPYING.LGPLv3" "$OUT/ffmpeg-LICENSE.txt"
cp "$LAME_SRC/COPYING" "$OUT/lame-COPYING.txt"
cp "$H264_SRC/LICENSE" "$OUT/openh264-LICENSE.txt"
sed -n '/^License:/,$p' "$WORK/configure.log" | head -3 >"$OUT/ffmpeg-build.txt" || true
echo "built $(du -h "$OUT/ffmpeg" | cut -f1)"
rm -rf "$WORK"

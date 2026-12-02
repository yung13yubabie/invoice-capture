#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
    printf 'Usage: %s <output_dir>\n' "$0" >&2
    exit 2
fi

export LC_ALL=C
ffmpeg_version=7.1.6
zlib_version=1.4
ffmpeg_sha256=d1406dea139dba8b99409d78222272fe25fe30cc5dad7e11c70874f45e4ed17f
zlib_sha256=02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584
ffmpeg_archive="ffmpeg-$ffmpeg_version.tar.xz"
zlib_archive="zlib-$zlib_version.tar.gz"
ffmpeg_url="https://ffmpeg.org/releases/$ffmpeg_archive"
zlib_url="https://zlib.net/$zlib_archive"
cross=x86_64-w64-mingw32-
jobs=${FFMPEG_BUILD_JOBS:-$(nproc)}

mkdir -p -- "$1"
output_dir=$(cd -- "$1" && pwd -P)
work_dir=$(mktemp -d)
trap 'rm -rf -- "$work_dir"' EXIT
cd -- "$work_dir"

curl --fail --silent --show-error --location --proto '=https' --retry 3 "$ffmpeg_url" -o "$ffmpeg_archive"
curl --fail --silent --show-error --location --proto '=https' --retry 3 "$zlib_url" -o "$zlib_archive"
printf '%s  %s\n' "$ffmpeg_sha256" "$ffmpeg_archive" "$zlib_sha256" "$zlib_archive" | sha256sum --check --strict
tar -xJf "$ffmpeg_archive"
tar -xzf "$zlib_archive"

make -C "zlib-$zlib_version" -f win32/Makefile.gcc "PREFIX=$cross" -j "$jobs" libz.a

# The CLI reads MP4/MOV and emits raw frames or PNG using the same options as video/decoder.rs.
configure_flags=(
    --arch=x86_64 --target-os=mingw32 --enable-cross-compile "--cross-prefix=$cross"
    --disable-autodetect --disable-x86asm --disable-doc --disable-debug
    --disable-network --disable-gpl --disable-nonfree --disable-version3
    --enable-static --disable-shared --disable-ffplay --disable-ffprobe --disable-avdevice
    --disable-everything --enable-decoders --enable-parsers
    --enable-demuxer=mov --enable-muxer=rawvideo,image2pipe
    --enable-encoder=rawvideo,png --enable-protocol=file,pipe
    --enable-filter=select,scale,format,showinfo,setsar,pad,hflip,vflip,rotate,transpose
    --enable-zlib --pkg-config=false
    "--extra-cflags=-I../zlib-$zlib_version"
    "--extra-ldflags=-L../zlib-$zlib_version -static"
)

cd -- "ffmpeg-$ffmpeg_version"
./configure "${configure_flags[@]}"

for feature in MOV_DEMUXER H264_DECODER HEVC_DECODER RAWVIDEO_MUXER IMAGE2PIPE_MUXER RAWVIDEO_ENCODER PNG_ENCODER FILE_PROTOCOL PIPE_PROTOCOL SELECT_FILTER SCALE_FILTER FORMAT_FILTER SHOWINFO_FILTER SETSAR_FILTER PAD_FILTER TRANSPOSE_FILTER; do
    grep -xF "#define CONFIG_$feature 1" config_components.h
done
for feature in GPL NONFREE NETWORK VERSION3; do
    grep -xF "#define CONFIG_$feature 0" config.h
done

make -j "$jobs" ffmpeg.exe
"${cross}strip" ffmpeg.exe
"${cross}objdump" -f ffmpeg.exe | grep -F 'file format pei-x86-64'

install -m 755 ffmpeg.exe "$output_dir/ffmpeg.exe"
install -m 644 "../$ffmpeg_archive" "$output_dir/ffmpeg-source.tar.xz"
install -m 644 COPYING.LGPLv2.1 "$output_dir/ffmpeg-LICENSE.txt"
install -m 644 "../$zlib_archive" "$output_dir/zlib-source.tar.gz"
install -m 644 "../zlib-$zlib_version/LICENSE" "$output_dir/zlib-LICENSE.txt"
{
    printf 'FFmpeg %s (LGPL 2.1 or later)\n%s\nSource SHA-256: %s\n\n' "$ffmpeg_version" "$ffmpeg_url" "$ffmpeg_sha256"
    printf 'zlib %s (zlib license)\n%s\nSource SHA-256: %s\n\n' "$zlib_version" "$zlib_url" "$zlib_sha256"
    printf 'Both source archives are unmodified. Extract them next to one another.\n\n'
    "${cross}gcc" --version | sed -n '1p'
    printf 'make -C %q -f win32/Makefile.gcc PREFIX=%q libz.a\n' "zlib-$zlib_version" "$cross"
    printf 'cd %q\n./configure' "ffmpeg-$ffmpeg_version"
    printf ' %q' "${configure_flags[@]}"
    printf '\nmake ffmpeg.exe\n%sstrip ffmpeg.exe\n' "$cross"
    printf '\nBuilt executable SHA-256: '
    sha256sum ffmpeg.exe | cut -d ' ' -f1
} > "$output_dir/ffmpeg-BUILD.txt"

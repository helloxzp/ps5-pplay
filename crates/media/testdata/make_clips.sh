#!/bin/sh
# Regenerates the media test clips. Raw Annex-B elementary streams, shaped like a Remote Play
# dump: parameter sets first, then one access unit per frame, no B-frames, an IDR every 30 frames.
#
#   sh crates/media/testdata/make_clips.sh            # the three small committed clips
#   sh crates/media/testdata/make_clips.sh --large    # also clip_1080p60.h265 (not committed)
#
# Needs ffmpeg with libx264 and libx265.
set -eu
cd "$(dirname "$0")"

SRC="-f lavfi -i testsrc2=size=320x180:rate=30"
COMMON="-hide_banner -loglevel error -y"

# x264: no B-frames, closed GOP of 30, access-unit delimiters like the console sends.
ffmpeg $COMMON $SRC -t 2 -c:v libx264 -profile:v high -pix_fmt yuv420p \
  -preset veryfast -tune zerolatency -b:v 400k \
  -x264-params "keyint=30:min-keyint=30:scenecut=0:bframes=0:aud=1:repeat-headers=1" \
  -bsf:v h264_mp4toannexb -f h264 h264_8bit.h264

X265="keyint=30:min-keyint=30:scenecut=0:bframes=0:repeat-headers=1:aud=1:log-level=error"

ffmpeg $COMMON $SRC -t 2 -c:v libx265 -profile:v main -pix_fmt yuv420p \
  -preset veryfast -tune zerolatency -b:v 400k -x265-params "$X265" \
  -bsf:v hevc_mp4toannexb -f hevc hevc_8bit.h265

ffmpeg $COMMON $SRC -t 2 -c:v libx265 -profile:v main10 -pix_fmt yuv420p10le \
  -preset veryfast -tune zerolatency -b:v 400k -x265-params "$X265" \
  -bsf:v hevc_mp4toannexb -f hevc hevc_10bit.h265

if [ "${1:-}" = "--large" ]; then
  # The realistic clip for `cargo run -p media --example play_clip`. Too big to commit.
  ffmpeg $COMMON -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 5 -c:v libx265 \
    -x265-params "repeat-headers=1:bframes=0:log-level=error" \
    -bsf:v hevc_mp4toannexb -f hevc clip_1080p60.h265
fi

ls -l ./*.h264 ./*.h265

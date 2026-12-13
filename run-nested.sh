#!/bin/sh
# Try NeoOS 9 in a window inside your current desktop (needs Xephyr).
#   ./run-nested.sh [WIDTHxHEIGHT]
cd "$(dirname "$0")"
SIZE=${1:-1024x768}
if ! command -v Xephyr >/dev/null 2>&1; then
    echo "Xephyr is needed (package xorg-server-xephyr / xserver-xephyr)." >&2
    exit 1
fi
[ -x target/release/neoos9 ] || cargo build --release || exit 1
D=:9
while [ -e /tmp/.X11-unix/X${D#:} ]; do D=:$(( ${D#:} + 1 )); done
Xephyr $D -screen "$SIZE" -ac -br -noreset -resizeable &
XP=$!
sleep 1
DISPLAY=$D ./target/release/neoos9 session
kill $XP 2>/dev/null

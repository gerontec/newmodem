#!/bin/bash
# Turns the file "config" into the settings and the sound for the build
set -e; cd "$(dirname "$0")"
[ -f config ] || { echo "copy config.example to config and fill it in"; exit 1; }
. ./config
[[ "$PEER" =~ ^([0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2}$ ]] || { echo "PEER is not a Bluetooth address"; exit 1; }
cat > sdkconfig.local <<S
CONFIG_SENTENCE_PEER="$PEER"
CONFIG_SENTENCE_NAME="$NAME"
CONFIG_SENTENCE_TIMES=$TIMES
CONFIG_SENTENCE_BITPOOL=$BITPOOL
CONFIG_SENTENCE_TRIES=$TRIES
CONFIG_SENTENCE_PAUSE=$PAUSE
CONFIG_ESPTOOLPY_FLASHSIZE_$FLASH=y
S
ffmpeg -loglevel error -y -i "$AUDIO" -af loudnorm=I=-16:TP=-2 -ac 1 -ar 44100 -f s16le main/sentence.pcm
rm -f sdkconfig

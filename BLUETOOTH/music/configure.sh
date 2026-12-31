#!/bin/bash
# Turns the file "config" into the settings and the sound for the build
set -e; cd "$(dirname "$0")"
[ -f config ] || { echo "copy config.example to config and fill it in"; exit 1; }
. ./config
CHIP=${CHIP:-esp32s3}
[ -f "sdkconfig.defaults.$CHIP" ] || { echo "CHIP must be esp32s3 or esp32c6"; exit 1; }
[[ "$PEER" =~ ^([0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2}$ ]] || { echo "PEER is not a Bluetooth address"; exit 1; }
cat > sdkconfig.local <<S
CONFIG_IDF_TARGET="$CHIP"
CONFIG_SENTENCE_PEER="$PEER"
CONFIG_SENTENCE_NAME="$NAME"
CONFIG_SENTENCE_TITLE="$TITLE"
CONFIG_SENTENCE_ARTIST="$ARTIST"
CONFIG_SENTENCE_BITPOOL=$BITPOOL
CONFIG_SENTENCE_VERSION=$BEEPS
CONFIG_ESPTOOLPY_FLASHSIZE_$FLASH=y
S
if [ "$PEER_ENCRYPTION" = yes ]; then echo CONFIG_SOFTBR_PEER_ENCRYPTION=y >> sdkconfig.local; fi
ffmpeg -loglevel error -y -i "$AUDIO" -t "$SECONDS_MAX" -af loudnorm=I=-16:TP=-2 -ac 1 -ar 44100 -f s16le main/sentence.pcm
rm -rf sdkconfig build

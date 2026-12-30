#!/bin/sh
# On the gateway: start the concentrator, then record from radio B.
# usage: iqcap.sh MHZ BLOCKS [GAIN] > samples
# LoRaWAN must be off (see README.md).
for p in $(pidof fwd test_loragw_hal_rx iqcap); do kill -9 $p; done
/usr/bin/reset_lgw.sh start >/dev/null 2>&1
test_loragw_hal_rx -d /dev/spidev1.0 -r 1250 -k 0 -a 867.5 -b 868.5 -n 9999 >/tmp/halrx.log 2>&1 &
sleep 5
# The radios keep running when the test program is killed
kill -9 $(pidof test_loragw_hal_rx) || { cat /tmp/halrx.log >&2; exit 1; }
sleep 1
exec /tmp/iqcap "$@"

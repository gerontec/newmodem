#!/bin/sh
# On the gateway: listen for light aircraft and LoRa at the same time.
# usage: air868.sh [LORAWAN_SERVER [fanet]]     The forwarder must be off (see README.md).
# The forwarder of Dragino sets up the SX1302 with all LoRa channels and is then
# killed: the chip keeps its settings, and air868 takes over.
for p in $(pidof fwd fwd_sx1302 test_loragw_hal_rx iqcap air868); do kill -9 $p; done
F=/usr/bin/fwd
[ -x /usr/bin/fwd_syncword ] && F=/usr/bin/fwd_syncword
/usr/bin/reset_lgw.sh start >/dev/null 2>&1
$F >/tmp/fwd.log 2>&1 &
sleep 15
kill -9 $(pidof fwd fwd_sx1302) || { tail /tmp/fwd.log >&2; exit 1; }
sleep 1
EUI=$(sed -n 's/.*"gateway_ID": *"\([0-9A-Fa-f]*\)".*/\1/p' /etc/lora/local_conf.json)
exec /usr/bin/air868 ${1:+$EUI $1} $2

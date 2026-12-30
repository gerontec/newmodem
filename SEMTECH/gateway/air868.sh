#!/bin/sh
# On the gateway: listen for light aircraft and LoRa at the same time.
# usage: air868.sh [LORAWAN_SERVER [fanet|fanet-always]]     The forwarder must be off (see README.md).
# The forwarder of Dragino sets up the SX1302 with all LoRa channels and is then
# killed: the chip keeps its settings, and air868 takes over.
for p in $(pidof fwd fwd_sx1302 test_loragw_hal_rx iqcap air868); do kill -9 $p; done
start_chip() {
	/usr/bin/reset_lgw.sh start >/dev/null 2>&1
	"$@" >/tmp/fwd.log 2>&1 &
	sleep 15
	kill -9 $(pidof fwd fwd_sx1302) 2>/dev/null
}
F=/usr/bin/fwd
[ -x /usr/bin/fwd_syncword ] && F=/usr/bin/fwd_syncword
# Our own build of fwd, if it is installed (build-fwd.sh); if it does not start, the one of Dragino
O=/usr/lib/air868
P=/usr/lib/libsx1302syncword.so
[ -f $P ] || P=
if [ -x $O/fwd_sx1302 ] && start_chip env LD_LIBRARY_PATH=$O LD_PRELOAD=$P $O/fwd_sx1302; then
	echo "chip started with our own build" >&2
else
	start_chip $F || { tail /tmp/fwd.log >&2; exit 1; }
	echo "chip started with the program of Dragino" >&2
fi
sleep 1
EUI=$(sed -n 's/.*"gateway_ID": *"\([0-9A-Fa-f]*\)".*/\1/p' /etc/lora/local_conf.json)
exec /usr/bin/air868 ${1:+$EUI $1} $2

#!/bin/sh
# On the gateway: listen for light aircraft and LoRa at the same time.
# usage: air868.sh [LORAWAN_SERVER [fanet|fanet-always]]     The forwarder must be off (see README.md).
# The forwarder of Dragino sets up the SX1302 with all LoRa channels and is then
# killed: the chip keeps its settings, and air868 takes over.
# With "fanet", in daylight every second start listens to FANET instead of the normal
# channel of the service receiver. air868 ends after some minutes and procd starts this
# script again. This full reset is also the cure for a receiver that has got stuck.
for p in $(pidof fwd fwd_sx1302 test_loragw_hal_rx iqcap air868); do kill -9 $p; done
start_chip() {
	/usr/bin/reset_lgw.sh start >/dev/null 2>&1
	"$@" >/tmp/fwd.log 2>&1 &
	sleep 15
	kill -9 $(pidof fwd fwd_sx1302) 2>/dev/null
}
# Hours in UTC between which paragliders fly in central Europe, by month
flying_hours() {
	set -- 7-16 6-17 5-18 4-19 3-19 3-20 3-20 4-19 4-18 5-17 6-16 7-16
	m=$(date -u +%m); shift $((${m#0} - 1)); h=$(date -u +%H); h=${h#0}
	[ $h -ge ${1%-*} ] && [ $h -lt ${1#*-} ]
}
MODE=-
MINUTES=60
if [ "$2" = fanet-always ]; then MODE=fanet
elif [ "$2" = fanet ] && flying_hours; then
	MINUTES=10
	[ "$(cat /tmp/air868.mode 2>/dev/null)" = fanet ] || MODE=fanet
fi
F=/usr/bin/fwd
[ -x /usr/bin/fwd_syncword ] && F=/usr/bin/fwd_syncword
# Our own build of fwd, if it is installed (build-fwd.sh); if it does not start, the one of Dragino
O=/usr/lib/air868
P=/usr/lib/libsx1302syncword.so
[ -f $P ] || P=
[ $MODE = fanet ] && P="$O/fanetstart.so $P"
if [ -x $O/fwd_sx1302 ] && start_chip env LD_LIBRARY_PATH=$O LD_PRELOAD="$P" $O/fwd_sx1302; then
	echo "chip started with our own build" >&2
else
	start_chip $F || { tail /tmp/fwd.log >&2; exit 1; }
	MODE=-
	echo "chip started with the program of Dragino" >&2
fi
sleep 1
EUI=$(sed -n 's/.*"gateway_ID": *"\([0-9A-Fa-f]*\)".*/\1/p' /etc/lora/local_conf.json)
echo $MODE >/tmp/air868.mode
[ -n "$1" ] || exec /usr/bin/air868
exec /usr/bin/air868 $EUI $1 $MODE $MINUTES

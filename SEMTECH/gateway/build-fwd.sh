#!/bin/sh
# Builds Dragino's program fwd and the library of the SX1302 from their public source,
# for the Dragino DLOS8N (OpenWrt 18.06, ar71xx, musl). Result: own/fwd_sx1302, own/libsx1302hal.so.
# Needs the OpenWrt SDK 18.06.9 (see Makefile), git, curl, unzip. Edit the values in build/ and run
# it again to try other settings for reception.
set -e
cd "$(dirname "$0")"
TC=${SDK:-$HOME/openwrt-sdk-18.06.9-ar71xx-generic_gcc-7.3.0_musl.Linux-x86_64}/staging_dir/toolchain-mips_24kc_gcc-7.3.0_musl
export STAGING_DIR=$TC
X=$TC/bin/mips-openwrt-linux-musl-
COMMIT=f3145cb8a29d400a40801c84de01c6eaa809c3e1
SQLITE=sqlite-amalgamation-3310100   # the version on the gateway
if [ ! -d build ]; then
    git clone -q https://github.com/dragino/dragino_fwd_src build
    git -C build checkout -q $COMMIT
    # As in Dragino's own firmware: pin 6 is an input, pin 7 an output
    sed -i 's/GPIO_DIR_L_DIRECTION, 0x7F)/GPIO_DIR_L_DIRECTION, 0xBF)/' build/src/sx1302hal/src/loragw_sx1302.c
    # Gain of both radios from the environment: ANA_GAIN 1..13, DEC_GAIN (attenuation) 4..15; not set: automatic
    sed -i 's/^int lgw_start(void) {/static uint8_t gain(const char *name) { const char *v = getenv(name); return v \&\& *v ? atoi(v) : SX1302_AGC_RADIO_GAIN_AUTO; }\n&/
        s/\.type, SX1302_AGC_RADIO_GAIN_AUTO, SX1302_AGC_RADIO_GAIN_AUTO,/.type, gain("ANA_GAIN"), gain("DEC_GAIN"),/' build/src/sx1302hal/src/loragw_hal.c
    grep -q 'gain("DEC_GAIN")' build/src/sx1302hal/src/loragw_hal.c
    # A database of its own: the one of Dragino's program has other columns
    sed -i 's|/tmp/lgwdb.sqlite|/tmp/fwd-own.sqlite|' build/src/fwd/inc/db.h
    curl -sfL -o build/sqlite.zip https://www.sqlite.org/2020/$SQLITE.zip
    unzip -qoj build/sqlite.zip "$SQLITE/sqlite3.[ch]" -d build/sqlite
fi
cd build/src
F="-O2 -mips32r2 -mtune=24kc -msoft-float -I$PWD/../sqlite"
# The libraries on the gateway cannot be linked against (no section table), so build the same ones here
[ -f ../sqlite/libsqlite3.so ] || ${X}gcc $F -fPIC -shared -Wl,-soname,libsqlite3.so.0 -o ../sqlite/libsqlite3.so ../sqlite/sqlite3.c -lpthread
[ -f ../sqlite/libmpsse.so ] || echo | ${X}gcc -msoft-float -shared -o ../sqlite/libmpsse.so -x c -
CFLAGS=$F make -s -e -C libmqtt CC=${X}gcc
CFLAGS=$F make -s -C sx1302hal libsx1302hal.so CROSS_COMPILE=$X LDEF='-DCFG_bdate="\"own build\"" -DCFG_version="\"3.2.2\""'
rm -rf build_fwd_sx1302; cp -r fwd build_fwd_sx1302
CFLAGS=$F make -s -e -C build_fwd_sx1302 fwd_sx1302 SX1302MOD=1 CC="${X}gcc -Wl,--as-needed -L$PWD/../sqlite"
cd ../..
mkdir -p own
cp build/src/build_fwd_sx1302/fwd_sx1302 build/src/sx1302hal/libsx1302hal.so own/
${X}strip own/*
ls -l own

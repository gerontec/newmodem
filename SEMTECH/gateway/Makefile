# Builds iqcap and air868 for the Dragino DLOS8N (OpenWrt 18.06, ar71xx, musl).
SDK ?= $(HOME)/openwrt-sdk-18.06.9-ar71xx-generic_gcc-7.3.0_musl.Linux-x86_64
TC  := $(SDK)/staging_dir/toolchain-mips_24kc_gcc-7.3.0_musl
CC  := $(TC)/bin/mips-openwrt-linux-musl-gcc
export STAGING_DIR := $(TC)

all: iqcap air868 gain
iqcap air868 gain: %: %.c libsx1302hal.so
	$(CC) -O2 -Wall -Wextra -std=gnu99 -o $@ $< -L. -l:libsx1302hal.so
# separate, because it needs the header files that build-fwd.sh downloads
fanetstart.so: fanetstart.c
	$(CC) -msoft-float -O2 -Wall -Wextra -std=gnu99 -shared -fPIC -Ibuild/src/sx1302hal/inc -o $@ $< -ldl
libsx1302hal.so: stub.c
	$(CC) -shared -fPIC -o $@ $<
fetest: fetest.c libsx1302hal.so
	$(CC) -O2 -Wall -Wextra -std=gnu99 -o $@ $< -L. -l:libsx1302hal.so
clean:
	rm -f fanetstart.so iqcap air868 gain fetest libsx1302hal.so

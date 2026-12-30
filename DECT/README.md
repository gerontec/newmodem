# DECT on the ESP32-S3

Three things that share the DECT packet format:

- **A receiver for the DECT band**, 1880 to 1900 MHz. All ten carriers fit into
  one tuning. It lists the bursts with carrier, place in the 10 ms frame, length
  and level. **It never transmits there.**
- **A decoder for the control field** (A-field) of these packets: who the base
  is, what it announces, and messages about the connection. Speech is not
  decoded.
- **A DECT-like link between two of our own boards at 2403 MHz**, in the
  2.4 GHz band that needs no licence: packets of 424 bits at 1.152 Mbit/s with
  Gaussian frequency shift keying, every 10 ms, the phone 5 ms after the base.
  Instead of speech there is known noise, to count wrong bits.

The link is **not a DECT base**: no real DECT phone can hear it, and it has no
registration, no encryption and no speech.

The report is [`esp32-s3DECT.pdf`](esp32-s3DECT.pdf).

| The link over 120 s at 2403 MHz | |
|---|---|
| Packets, base to phone | 12000 of 12000 read, no wrong bit |
| Packets, phone to base | 12001 read, 1 wrong bit |
| Speech channel this stands for | 32 kbit/s each way |
| Time to find the base, and to connect | 97 ms, 46 ms |
| Frequency error left after correcting both crystals | -2.1 to +0.7 kHz |
| Computing time of the phone for each 10 ms | 4.0 ms to receive, 4.2 ms to make a packet |

The boards stood in one room; the range was not tested.

## Before you use it

- The ESP32-S3 is specified for 2.4 GHz only. Receiving at 1.9 GHz works, but
  nothing about it is guaranteed; see [the measurement](../MEASUREMENT-ESP32-S3/README.md).
- Do not change the link to transmit at 1.9 GHz over an antenna. In Germany the
  general assignment for DECT (Vfg. 102/2024) asks for equipment that conforms
  to the rules and is marked so, which this board is not.
- The link sends about 1 mW at most (±5 dB). Its settings refuse frequencies outside 2403 to
  2480 MHz. It does not listen before it sends, and may disturb Wi-Fi channel 1.
- Watch and decode your own equipment only.

## Running it

```sh
cd firmware
NEWMODEM_SERIAL=1 NEWMODEM_XTAL_PPB=12600 NEWMODEM_SCAN_NR=0 cargo build --release --bin phone --bin dect_base
esptool --chip esp32s3 elf2image --flash-mode dio --flash-freq 80m --flash-size 16MB \
    -o ../DECT/base.bin target/xtensa-esp32s3-none-elf/release/dect_base
```

`NEWMODEM_XTAL_PPB` is the error of the receiving board's crystal, see
[`../LTE/README.md`](../LTE/README.md). Flash `phone` as any firmware of this
repository. Then, from this directory:

```sh
cargo run --release -- listen 60 --port /dev/ttyACM0
cargo run --release -- decode 10 --port /dev/ttyACM0
```

For the link, write [`dect.conf`](dect.conf) into the base's image with the
program in `../LTE`, load it over the air into an application partition of the
second board, and call it:

```sh
cargo run --release --manifest-path ../LTE/Cargo.toml -- image base.bin base-set.bin --conf dect.conf
cargo run --release -- call 120 --port /dev/ttyACM0
```

The base never marks itself as good: with a bootloader that rolls back, the
firmware from before is back after the call, or when no phone came.

## Files

| File | What it is |
|---|---|
| `firmware/src/dect_field.rs` | Synchronises to a packet and reads its control field |
| `firmware/src/dect_link.rs` | The packets of the link: making and reading them |
| `firmware/src/dect_phone.rs` | The phone's side of the link |
| `firmware/src/bin/dect_base.rs` | The base's side of the link |
| `firmware/src/phone_scan.rs` | `dect` and `decode`: the receiver for the DECT band |
| `DECT/` | The program for the PC, the settings and the report |

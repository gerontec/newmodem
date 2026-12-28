# A private link between two ESP32-S3

One board is a small cell in the manner of LTE, the other one a phone. The
phone finds the cell, both prove to each other that they have the same SIM key,
then the phone tests the speed both ways, detaches, and starts over.

It is **not LTE** beyond the search and the SIM: the sync signals, the broadcast
block (MIB) and MILENAGE follow the standard, the messages and the data bursts
are a simpler format of our own. No ordinary phone can use the cell, the data
is not encrypted, and there is no internet access behind it.

The full description, with the frame structure, the login as a flowchart, field
strength and speed, is in [`docs/lte-simulate.pdf`](../../docs/lte-simulate.pdf).

| What was measured over 3.40 m | |
|---|---|
| Attach | under 0.5 s once the cell is found |
| Speed over 300 s | 489 kbit/s to the phone, 575 kbit/s to the cell, taking turns |
| Highest speed of a block | 646 kbit/s |
| Transmit power | about 1 mW at most (±5 dB) |

What limits the speed is the computing time, 9 ms for a burst of 0.79 ms.

## Before you transmit

It sends at 2475 MHz, 4.5 MHz wide. In the EU, 2400 to 2483.5 MHz need no
licence at up to 10 mW; look up what holds where you are. The programs refuse
frequencies outside 2403 to 2480 MHz. The boards do not listen before they
send, and they may disturb Wi-Fi and Bluetooth nearby.

The SIM in `link.conf`, which is also built in, is for tests only (network
001-01). It is public here and therefore protects nothing.

## Running it

Both boards are ESP32-S3; the PSRAM is used if there is one. This builds the
two programs (Espressif's Rust toolchain is needed, see the main README):

```sh
cd firmware
NEWMODEM_SERIAL=1 NEWMODEM_XTAL_PPB=12600 NEWMODEM_SCAN_NR=0 cargo build --release --bin phone --bin cell
esptool --chip esp32s3 elf2image --flash-mode dio --flash-freq 80m --flash-size 16MB \
    -o ../lab/link/cell.bin target/xtensa-esp32s3-none-elf/release/cell
```

`NEWMODEM_XTAL_PPB` is the error of the phone board's crystal; `cells` finds it
out from LTE cells and prints it. Leave out `NEWMODEM_SERIAL=1` if the board is
connected by its own USB port instead of a serial chip.

Flash the phone as any firmware of this repository. For the cell, write the
settings into the image first, then load it into an application partition,
for instance by an update over the air:

```sh
cd lab/link
cargo run --release -- image cell.bin cell-set.bin --conf link.conf
cargo run --release -- run --port /dev/ttyACM0 --conf link.conf --log speed.csv
```

The cell never marks itself as good. With a bootloader that rolls back, any
restart brings the previous firmware back: after the order to stop, when no
phone came for `wait` seconds, or by the watchdog after 90 s.

## Settings

[`link.conf`](link.conf) is optional: the same values are built in. The phone is
given them before each round, the cell when `image` writes them into its
finished image. Nothing is compiled for a change. `link = off` ends the loop
after the block that is running and sends the cell home.

## Files

| File | What it is |
|---|---|
| `firmware/src/bin/cell.rs` | The cell |
| `firmware/src/bin/phone.rs`, `phone_scan.rs`, `caller.rs` | The phone; else it lists cells like `cells.rs` and only receives |
| `firmware/src/link.rs` | The waveform, the messages and the settings |
| `firmware/src/air.rs`, `bursts.rs` | Playing samples; receiving bursts |
| `examples/broadcast.rs` | Makes `firmware/broadcast.bin`, the cell's broadcast, and checks it |
| `examples/link.rs` | Tries the waveform on a PC, with noise |
| `lab/link/` | The program for the PC |

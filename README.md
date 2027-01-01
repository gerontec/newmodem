# nrwave

5G NR for a small phone (UE), in Rust. `no_std`, no heap, no floating point at
run time, no dependencies. Runs on a PC and on an ESP32-S3.

**[How far can the radio of the ESP32-S3 be tuned?](MEASUREMENT-ESP32-S3/README.md)** Measured 1844 to
2813 MHz, and why: crystal, divider and oscillator. Specified are 2.4 GHz only.

**What works and what does not: [Are we 5G yet?](ARE_WE_5G_YET.md)** In short:
it registers and pings against an OCUDU cell, in simulation and, on an ESP32-S3
with its own radio, over the air, and hands over between two cells on the
cell's order, from its own measurement reports.

**Report (PDF): [LTE simulation with two ESP32-S3](LTE/lte-simulate.pdf)**: complete
setup, cell identity, login, frame decoding, field strength and speed test.

**Report (PDF): [DECT with the ESP32-S3](DECT/esp32-s3DECT.pdf)**: receiving the DECT
band, and a DECT-like link at 2403 MHz between two boards.

**Report (PDF): [Bluetooth music from an ESP32-S3](BLUETOOTH/esp32-s3-bluetooth.pdf)**: sound on an
ordinary receiver over classic Bluetooth, which the chip is not specified for, with pairing and
encryption, and how to repeat it. The Bluetooth stack is [BareTooth](https://github.com/pcider/baretooth).

**Report (PDF): [Listening to aircraft with Semtech LoRa chips](SEMTECH/semtech-aircraft.pdf)**: an SX1262
hears transponders on 1090 MHz, above its data sheet limit, but cannot read them; with a restart plan. Receive only.

## newmodem and NoModem

[NoModem](https://github.com/jonathanmuller/NoModem) showed that the
ESP32-S3's Wi-Fi radio can record and play raw samples, and used it as an LTE
phone. newmodem takes the same idea to 5G NR. It is a separate implementation
in Rust and shares no code with NoModem (AGPL-3.0) or esp-sdr (GPL-3.0); only
facts about the hardware were learnt from them. See
[THIRD_PARTY.md](THIRD_PARTY.md).

## What is in it

| Module | What it is |
|---|---|
| `phone` | The way in: from switching on to sending packets |
| `ue` | What to receive and send when |
| `stack` | MAC, RLC, PDCP, RRC, NAS |
| `phy` | Waveforms and codes, each usable alone |
| `crypto` | AES, SHA-256, MILENAGE |
| `card` | A SIM card or eSIM chip over its contacts (ISO 7816, T=0) |
| `radio` | What a radio has to do to be used here |
| `remote` | A radio at the other end of a serial line |
| `zmq` | A simulated radio that speaks to OCUDU (feature `zmq`) |

The phone built on it is called **newmodem**: a program for a PC and firmware
for the ESP32-S3.

## Layout

| Directory | What it is |
|---|---|
| `src/` | The library, `nrwave`, and the PC program `newmodem` (`src/bin`) |
| `firmware/` | newmodem for the ESP32-S3; a crate of its own, as it builds with Espressif's toolchain |
| `firmware/src/bin/cells.rs` | A receive-only program that lists the LTE and 5G cells around and the operators of the LTE ones, much as `iwlist scan` does for Wi-Fi |
| `firmware/src/bin/cell.rs`, `phone.rs` | A private link between two boards at 2475 MHz: search, login with a SIM key, speed test. Transmits; see [`LTE/`](LTE/README.md) |
| [`LTE/`](LTE/README.md) | The LTE-like link: program for the PC, settings, report |
| [`MEASUREMENT-ESP32-S3/`](MEASUREMENT-ESP32-S3/README.md) | Measurement of the tuning range, with the theory and the recordings |
| [`DECT/`](DECT/README.md) | A receiver for the DECT band and a DECT-like link at 2403 MHz between two boards |
| [`BLUETOOTH/`](BLUETOOTH/README.md) | Classic Bluetooth: plays a sound file on a speaker with BareTooth (AGPL-3.0), and a start of our own in Rust that holds a connection |
| [`SEMTECH/`](SEMTECH/README.md) | Aircraft reception with an SX1262 on a Pico and an SX1302 gateway; also a program that [collects all flights over any region](SEMTECH/README.md#flights-over-your-region-from-the-archive-of-adsblol) from the public archive of adsb.lol, without any receiver |
| `firmware-c6/` | The same program for the ESP32-C6, which has no floating point; `cargo build --release` in there |
| `firmware-s31/` | The same for the ESP32-S31, band 7 only; it builds, but has not been tried on a board |
| `firmware-c6/src/bin/client.rs`, `firmware-s31/src/bin/client.rs` | The receiving half of a phone: reads the home network from a SIM card or eSIM chip and names the cell of it to call. Does not transmit; not yet tried with a card |
| [`docs/esp32-5g.pdf`](docs/esp32-5g.pdf) | Report: what the cell lists showed, how the broadcast is decoded, how a phone registers in theory, and the wiring of an eSIM chip |
| [`LTE/lte-simulate.pdf`](LTE/lte-simulate.pdf) | Report on that link: frame structure, login, field strength, speed |
| `xtask/` | `cargo xtask`: builds, flashes and watches the firmware |
| `bench/` | Times the library on the ESP32-S3 |
| `tests/` | Tests against recordings of a live cell |
| `lab/` | The author's test setups; nothing else depends on it |

## Using it

Supply a radio by implementing `radio::Radio`: it records and sends bursts at
given times, at 7.68 MS/s, and at the higher rates of wider channels if it can
(`set_sample_rate_hz`). The phone looks for the cell in the narrow channel and
follows the width SIB1 gives. Then each step gives the type for the next one:

```rust
let mut memory = Box::new(Memory::new());
let carrier = Carrier { centre_hz: 2_489_000_000, ssb_offset: -10 };
let mut phone = Phone::new(radio, &mut memory, carrier);

let camped = phone.camp()?;                        // finds the cell, reads SIB1
let mut connected = camped.connect(sim, identity)?; // calls it
loop {
    connected.slot(&mut |event| { /* address, packets, release */ })?;
    if connected.address().is_some() {
        connected.send(&packet);
    }
}
```

`Memory` is about 180 KB and belongs in a `static` on a microcontroller.

## Quick start

On a PC, against an OCUDU or srsRAN gNB on the ZeroMQ radio:

```sh
cargo newmodem ping --arfcn 497800 --ssb-arfcn 497770 --sim my.sim
```

The two channel numbers are the `dl_arfcn` and `dl_ssb_arfcn` that the gNB
prints when it starts. `my.sim` holds the SIM card: identity (IMSI), key and
OPc, separated by spaces, as the core knows it. The gNB is looked for at
`localhost:4556` (`--gnb`), its sample rate is found by itself, and the phone
pings `10.45.0.1` (`--to`). `cargo newmodem help` lists the rest.

On an ESP32-S3 board, with the [Espressif Rust toolchain](https://docs.espressif.com/projects/rust/book/)
(`espup install`) and `cargo install espflash`:

```sh
cp my.sim newmodem.sim     # git ignores it; built into the firmware
cargo xtask doctor         # checks the tools, the SIM card and the board
cargo xtask run --arfcn 497800 --ssb-arfcn 497770
                           # builds, flashes, and shows what the board says
```

`cargo xtask help` lists the rest (`build`, `flash`, `monitor`, `ports`).
The board transmits: read [Before you transmit](#before-you-transmit) first.

## The firmware

`firmware/` is newmodem for an ESP32-S3 board with 16 MB of flash and PSRAM.
It was developed on a Waveshare ESP32-S3 industrial controller; any ESP32-S3
with an antenna on its Wi-Fi port should do. The Espressif Rust
toolchain (`espup`) is needed.

The SIM card is built in, from `newmodem.sim` (or `--sim FILE`, or
`NEWMODEM_SIM`): the identity (IMSI), the key and the OPc, separated by spaces,
key and OPc in hex. Without it the board waits for orders over USB
(`newmodem board`). `cargo xtask flash` writes the ESP-IDF bootloader and
partition table in `firmware/` with the program. Back up the board's flash
first (`espflash read-flash`).

The cell it expects: 5 MHz, 15 kHz subcarriers, TDD with one uplink slot in
five; tested on band n53. [Are we 5G yet?](ARE_WE_5G_YET.md) lists what is
and is not supported.

## The lab

[`lab/`](lab/README.md) holds the author's test setups, which need more than a
PC and a board: two OCUDU cells and a handover, LibreSDR boards as cells,
recordings. Nothing outside it depends on it.

## Before you transmit

This is an experiment. Sending on a band takes a licence or a shielded room.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Third-party material and what was learnt from other projects:
[THIRD_PARTY.md](THIRD_PARTY.md). In short: three 3GPP tables were transcribed
from OCUDU (BSD-3-Clause-Open-MPI, `LICENSES/`), the firmware ships Espressif's
ESP-IDF bootloader (Apache-2.0), and the ESP32-S3 sample engine's registers
were learnt from NoModem's `esp_sdr`, with no code taken.

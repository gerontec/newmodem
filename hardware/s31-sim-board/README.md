# ESP32-S31 SIM board, r0.1

A board for the `client` program: ESP32-S31 with an eSIM chip, a nano-SIM holder,
a microSD slot and a connector for an LTE/5G antenna. 72 x 62 mm, 4 layers.

**Designed, never built.** The KiCad design check reports no errors, but nobody has
tested the circuit. There is no schematic; the connections are in `pinout.csv`.

![Top side](board.png)

| Part | ESP32-S31 |
| --- | --- |
| eSIM, MFF2 (U2) | RST IO18, CLK IO19, I/O IO17, as in `firmware-s31/src/bin/client.rs` |
| nano SIM (J3) | RST IO14, CLK IO15, I/O IO13, detect IO16 |
| microSD (J4) | D0-D3 IO20-IO23, CLK IO24, CMD IO25, detect IO35 |
| USB-C (J5) | D- IO33, D+ IO34 (USB Serial/JTAG) |
| LED (D3) | IO40 |
| Antenna (J1, SMA) | J2 (U.FL), then a short U.FL cable to the module |

Both SIMs run on their own 3.0 V regulator (U4), because class B cards take 3.30 V at most.

## Files

- `s31-sim-board.kicad_pcb`: the board, KiCad 10
- `production/bom.csv`: bill of materials
- `production/gerbers.zip`, `production/cpl.csv`: fabrication and placement
- `build.py`, `routing.ses`, `finish.py`: how the board is made. `build.py placed.kicad_pcb`
  places parts and nets, [freerouting](https://github.com/freerouting/freerouting) 2.6.0 routed it,
  `finish.py placed.kicad_pcb routing.ses s31-sim-board.kicad_pcb` fills the copper.

## Check before ordering

- Order code of the module: it must be the 3U version, with the antenna connector.
- Pin numbers and pad size of the eSIM chip you buy, against its datasheet.
- Rotations in `cpl.csv`: assembly houses count them differently.
- The antenna line is 0.35 mm wide, for about 50 ohm over 0.21 mm of FR-4. It was not
  simulated; adjust it to the stackup of the manufacturer.
- The nano-SIM holder is hinged, not a push-in tray.

The radio has no filters for mobile bands and is not approved for them. Receive only,
or cabled in a shielded lab.

## License

Open source: MIT OR Apache-2.0, at your option, like the rest of the repository
(`LICENSE-MIT`, `LICENSE-APACHE`). This covers the board, the fabrication files and the
scripts. The footprint of the module is derived from Espressif's
[kicad-libraries](https://github.com/espressif/kicad-libraries) and stays under CC-BY-SA-4.0
with Espressif's exception for designs, see `THIRD_PARTY.md`.

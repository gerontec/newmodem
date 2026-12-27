# 5G USB gateway board, r0.2

A low-cost 5G data gateway: a certified 5G module in an M.2 slot, two nano-SIM holders and
an ESP32-S31 with Ethernet. The modem connects by USB to a Linux host, for example a router with
OpenWrt. 150 x 62 mm, 4 layers.

**Designed, never built.** The KiCad design check reports no errors, but nobody has
tested the circuit.

**Schematic: [schematic.pdf](schematic.pdf)** (6 pages; KiCad: `s31-sim-board.kicad_sch`). `schematic.py` draws it from the
nets of the board. `check_schematic.py` compares the two: all 558 pins agree, and the KiCad rule check (ERC) has no messages.
This shows that both say the same, not that the circuit works.

![Board with parts](board-parts.png)

![Board at an angle](board-3d.png)

Computer drawings, not photos. The ESP32-S31, the 5G module with its socket, the RJ45 jack, the USB-C sockets
and a few chips are simple boxes; the other part models are from the KiCad library.
The bare board:

![Top side without parts](board.png)

| Part | Connection |
| --- | --- |
| 5G module (J8, M.2 key B, 30 x 52 mm) | Fibocom FM150-AE, version -1X or -21 for Europe. Not the -0X (China) |
| USB-C "LINUX HOST" (J18) | USB 2.0 of the modem. The board takes no power from it |
| USB-C "POWER 5V 3A" (J5) | Supplies the whole board; also flashes the ESP32-S31 (D- IO33, D+ IO34) |
| SIM 1 (J3), SIM 2 (J17) | The two SIM ports of the modem, for example Telekom and Vodafone |
| eSIM, MFF2 (U2) | ESP32-S31: RST IO48, CLK IO49, I/O IO50. With R30-R33 instead of R34-R41 it replaces SIM 2 |
| Modem antennas ANT1-ANT4 (J9-J12, SMA) | U.FL J13-J16, then short cables to the module |
| Ethernet 10/100 (J20) | LAN8720A (U8) at the ESP32-S31: TXD0 IO8, TXD1 IO9, TXEN IO12, clock in IO13, CRS_DV IO15, RXD1 IO18, RXD0 IO19, MDC IO10, MDIO IO11, address 0 |
| Modem control | ESP32-S31: power IO45 (low = off), radio IO46 (low = off), reset IO47 (high = reset). On by default |
| microSD (J4) | D0-D3 IO20-IO23, CLK IO24, CMD IO25, detect IO35 |
| Antenna of the ESP32-S31 (J1, SMA) | J2 (U.FL), then a short cable to the module |

## What to know first

- **The two SIMs are not used at the same time.** The modem supports dual SIM, single standby:
  it switches between them, for example when one network fails. It does not add their speeds.
- **The Ethernet port belongs to the ESP32-S31, not to the modem.** The internet connection goes
  over USB to the Linux host, which passes it on by its own network ports.
- **USB 2.0 is the limit**, 480 Mbit/s minus overhead. The module could do more over USB 3.1 or PCIe.
- **OpenWrt does not run on the ESP32-S31.** It needs a processor that runs Linux.
- The `client` program uses IO17-IO19 for the eSIM. Change them to the pins above for this board.

## Linux and OpenWrt

The drivers `option` and `qmi_wwan` in Linux know the USB ID 2cb7:0104, which users report for the FM150
in mode 17 (`AT+GTUSBMODE=17`). Not tried with this board.

    # OpenWrt 25.12
    apk add kmod-usb-net-qmi-wwan kmod-usb-serial-option uqmi luci-proto-qmi
    uci set network.wwan=interface
    uci set network.wwan.proto='qmi'
    uci set network.wwan.device='/dev/cdc-wdm0'
    uci set network.wwan.apn='internet.telekom'    # Vodafone: web.vodafone.de
    uci add_list firewall.@zone[1].network='wwan'
    uci commit; service network restart

`AT+GTDUALSIM=0` selects SIM 1 and `AT+GTDUALSIM=1` SIM 2. This syntax is from the manual of the
FM350; the FM150-AE answers the query with the same values. Expect the modem to restart.

## Approval of the 5G module

- [Certified modules of Deutsche Telekom](https://hardware.iot.telekom.com/en/device/module/?telekom=true):
  lists FM150-AE and FM150-AE-21 (read on 27 December 2026).
- [Datasheet FM150-AE](https://hardware.iot.telekom.com/attachment/device_attachments/FIBOCOM%20FM150-AE%20Datasheet_V3.0.pdf)
  and [FM150-AE-21](https://hardware.iot.telekom.com/attachment/device_attachments/datasheet_re-fm5g150ae210_1.pdf).
- Vodafone: no proof found for the FM150-AE. The datasheet of the -21 names Vodafone (VDF) as planned
  or in progress. Ask Vodafone or Fibocom.
- The certificates cover the module. Whoever sells the finished board still has to assess it
  under the Radio Equipment Directive 2014/53/EU.

The radio of the ESP32-S31 itself has no filters for mobile bands and is not approved for them.
Receive only, or cabled in a shielded lab.

## Files

- `schematic.pdf`, `s31-sim-board.kicad_sch`, `sch-*.kicad_sch`, `gateway.kicad_sym`: schematic and its symbols
- `schematic.py`, `schematic_sheets.py`, `check_schematic.py`: draw and check the schematic
- `s31-sim-board.kicad_pcb`: the board, KiCad 10
- `production/bom.csv`: bill of materials
- `production/gerbers.zip`, `production/cpl.csv`: fabrication and placement
- `build.py`, `routing.ses`, `finish.py`: how the board is made. `build.py placed.kicad_pcb`
  places parts and nets, [freerouting](https://github.com/freerouting/freerouting) 2.6.0 routed it,
  `finish.py placed.kicad_pcb routing.ses s31-sim-board.kicad_pcb` fills the copper.

## Simulation of the modem supply

![Voltage at the modem](simulation/supply.png)

`simulation/supply.py` runs the 3.7 V supply (U5) in ngspice with a load of 0.1 A, then 2.5 A. The modem allows 3.135 to 4.4 V.

| Case | Modem lowest | Modem highest | U5 input lowest |
| --- | --- | --- | --- |
| Board as designed, 5.0 V, good cable | 3.61 V | 3.72 V | 4.45 V |
| Only the ceramic capacitors C20, C21 | 3.40 V | 3.78 V | 4.40 V |
| 5.0 V, long cable, worst fuse | 3.53 V | 3.70 V | 4.22 V |
| 4.75 V, long cable, worst fuse | 3.31 V | 3.68 V | 3.97 V |
| Load on and off at 5 kHz | 3.58 V | 3.73 V | 4.42 V |
| Load step to 4 A | 3.51 V | 3.73 V | 4.34 V |

The modem stays within its limits in every case. Two points to know:

- **Fuse F1** is a [1812L400/12GR](https://atta.szlcsc.com/upload/public/pdf/source/20251229/17F4AD28D83BA7679B4E0BC2F42C45F7.pdf).
  The simulated board takes 2.5 A from the 5 V input at full load; the fuse holds 4.0 A at 25 °C, 3.16 A at 50 °C,
  2.85 A at 60 °C and 2.38 A at 70 °C. The 3 A type planned first was too small when warm.
- **The input of U5 falls below the 4.5 V** that the [datasheet](https://www.ti.com/lit/ds/symlink/tps565208.pdf) recommends.
  It switches off at 3.6 V at most. Use a short, thick USB-C cable, at most about 0.1 ohm there and back.

C20-C23 add up to 480 uF; the datasheet recommends 20 to 68 uF. The simulation stays stable, but the control loop
of the chip is not published in detail and was modelled by assumption. Measure the load step on the first board.
If it oscillates, remove C22 and C23. Capacitor losses, cable and copper resistance are estimates.

## Cost of the parts

One board, parts only, without circuit board, assembly, shipping, customs and tax. Prices of 27 December 2026 in US dollars;
the list with sources is `production/cost.csv`.

| Group | USD |
| --- | --- |
| Chips, with the ESP32-S31 (8.22) | 11 |
| Connectors; 27 of it for five Samtec SMA jacks | 36 |
| Resistors, capacitors, coil, fuse, buttons | 4 |
| **Parts on the board** | **51** |
| 5G module FM150-AE, used | 139 |
| Antennas, cables, screws (estimate) | 26 |
| eSIM chip, optional | 23 |
| **All together** | **about 240** |

- The 5G module decides the price: [139](https://www.ebay.com/itm/306428232046) to [200](https://www.ebay.co.uk/itm/326162517718)
  used, [178](https://shop.richardsonrfpd.com/Products/Product/FM150-AE) at a distributor without stock.
- Generic SMA jacks cost about 0.41 each instead of 5.41 and save 25. Compare their pads with the footprint first.
- LCSC prices are for small quantities, but many small parts are only sold in packs of 10 to 100.

## Check before ordering

- **M.2 socket:** key B, 4.2 mm high, TE 2199230-3. The pins follow the manuals of the sister modules
  FM150-NA and FM350-GL; compare them with the manual of the version you buy.
- **Module variant:** used modules are often sold as "FM150-AE" without the suffix.
- **Power:** the manual gives up to 2.5 A at the modem. Use a supply with 5 V and 3 A; a USB port of a PC is not enough.
- Order code of the ESP32-S31 module: it must be the 3U version, with the antenna connector.
- Pin numbers and pad size of the eSIM chip you buy, against its datasheet.
- Rotations in `cpl.csv`: assembly houses count them differently.
- Impedances were calculated for 0.21 mm of FR-4, not simulated: antenna lines 0.35 mm (50 ohm),
  modem USB pair 0.25 mm with 0.2 mm gap (90 ohm). The autorouter drew the short Ethernet pairs without impedance control.
- The nano-SIM holders are hinged, not push-in trays. Card detection is not connected.

## License

Open source: MIT OR Apache-2.0, at your option, like the rest of the repository
(`LICENSE-MIT`, `LICENSE-APACHE`). This covers the board, the fabrication files and the
scripts. The footprint of the module is derived from Espressif's
[kicad-libraries](https://github.com/espressif/kicad-libraries) and stays under CC-BY-SA-4.0
with Espressif's exception for designs, see `THIRD_PARTY.md`.

# LTE USB gateway board, r0.3

A low-cost LTE data gateway: a certified LTE module in an M.2 slot, two nano-SIM holders and
an ESP32-S31 with Ethernet. The modem connects by USB to a Linux host, for example a router with
OpenWrt. 150 x 62 mm, 4 layers. Parts: about 63 US dollars.

Versions up to r0.2 used a 5G module, which alone cost 139 dollars or more. The slot still takes such cards:
there is a screw hole for 42 mm (LTE) and one for 52 mm (5G).

**Designed, never built.** The KiCad design check reports no errors, but nobody has
tested the circuit.

**Schematic: [schematic.pdf](schematic.pdf)** (6 pages; KiCad: `s31-sim-board.kicad_sch`). `schematic.py` draws it from the
nets of the board. `check_schematic.py` compares the two: all 558 pins agree, and the KiCad rule check (ERC) has no messages.
This shows that both say the same, not that the circuit works.

![Board with parts](board-parts.png)

![Board at an angle](board-3d.png)

Computer drawings, not photos. The ESP32-S31, the LTE module with its socket, the RJ45 jack, the USB-C sockets
and a few chips are simple boxes; the other part models are from the KiCad library.
The bare board:

![Top side without parts](board.png)

| Part | Connection |
| --- | --- |
| LTE module (J8, M.2 key B, 30 x 42 mm) | Fibocom FM101-GL-00. **Not the -12:** its USB 2.0 is only for updates and debugging |
| USB-C "LINUX HOST" (J18) | USB 2.0 of the modem. The board takes no power from it |
| USB-C "POWER 5V 3A" (J5) | Supplies the whole board; also flashes the ESP32-S31 (D- IO33, D+ IO34) |
| SIM 1 (J3) | First SIM port of the modem |
| SIM 2 (J17) | Second SIM port of the M.2 slot. May not work with this module, see below |
| Antennas | Cables from the modem and from the ESP32-S31 straight to SMA jacks in the case. J1, J2, J9-J16 are empty places for jacks on the board |
| eSIM, MFF2 (U2), not fitted | ESP32-S31: RST IO48, CLK IO49, I/O IO50. Only for the `client` program |
| Ethernet 10/100 (J20) | LAN8720A (U8) at the ESP32-S31: TXD0 IO8, TXD1 IO9, TXEN IO12, clock in IO13, CRS_DV IO15, RXD1 IO18, RXD0 IO19, MDC IO10, MDIO IO11, address 0 |
| Modem control | ESP32-S31: power IO45 (low = off), radio IO46 (low = off), reset IO47 (high = reset). On by default |
| microSD (J4) | D0-D3 IO20-IO23, CLK IO24, CMD IO25, detect IO35 |

## What to know first

- **The second SIM holder may stay without function.** The [hardware guide](https://manuals.plus/m/91f021429fc7259b32f6f6b519298e57d8f2fb986b966739a2558f1dc778b160) describes the two SIMs of the
  FM101-GL as one embedded eSIM and one SIM interface (seen only as an excerpt). Then Telekom goes into SIM 1 and Vodafone
  needs an eSIM profile in the module, or the other way round. The sister modules FM101-NA and FM101-CG have the second SIM on the
  same pins as this board. Ask the seller for the pin table before you count on two cards.
- Only one SIM is active at a time.
- **The Ethernet port belongs to the ESP32-S31, not to the modem.** The internet connection goes
  over USB to the Linux host, which passes it on by its own network ports.
- USB 2.0 (480 Mbit/s minus overhead) is enough: the module reaches 300 Mbit/s down and 50 Mbit/s up.
- **OpenWrt does not run on the ESP32-S31.** It needs a processor that runs Linux.
- The `client` program uses IO17-IO19 for the eSIM. Change them to the pins above for this board.

## Linux and OpenWrt

The drivers `cdc_mbim` and `option` in Linux know the module as [USB ID 2cb7:01a2](https://lore.kernel.org/linux-usb/20211115135906.52702-1-superzmj@fibocom.com/T/). Not tried with this board.

    # OpenWrt 25.12
    apk add kmod-usb-net-cdc-mbim kmod-usb-serial-option umbim luci-proto-mbim
    uci set network.wwan=interface
    uci set network.wwan.proto='mbim'
    uci set network.wwan.device='/dev/cdc-wdm0'
    uci set network.wwan.apn='internet.telekom'    # Vodafone: web.vodafone.de
    uci add_list firewall.@zone[1].network='wwan'
    uci commit; service network restart

Laptop modules can carry a transmit lock (FCC lock) that must be released after each start. Whether this one does is not known.

## Approval of the LTE module

- [Certified modules of Deutsche Telekom](https://hardware.iot.telekom.com/en/device/module/?telekom=true):
  lists FM101-GL-00, FM101-GL-12 and FM101R-GL (read on 27 December 2026).
- [Datasheet FM101-GL-00](https://hardware.iot.telekom.com/attachment/device_attachments/Fibocom%20FM101-GL-00%20Datasheet_V13_20220506.pdf): names Vodafone and DTAG (Telekom) among the approvals.
  It does not say whether the Vodafone approval covers Germany.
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

`simulation/supply.py` runs the 3.7 V supply (U5) in ngspice with a load of 0.1 A, then 2.5 A, the value of a 5G module.
The LTE module probably needs less. Both allow 3.135 to 4.4 V.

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
| Connectors | 7 |
| Resistors, capacitors, coil, fuse, buttons | 4 |
| **Parts on the board** | **23** |
| LTE module FM101-GL, new ([eBay](https://www.ebay.com/itm/395600206205)) | 25 |
| Antennas, cables, screws (estimate) | 16 |
| **All together** | **about 63** |

- The module is offered from [19 dollars](https://www.aliexpress.com/item/1005010692553880.html). Check that it is the -00.
- Finished LTE routers start near 60 euros, with case, Wi-Fi and approval. The board is worth building for its open design, not to save money.
- LCSC prices are for small quantities, but many small parts are only sold in packs of 10 to 100.

## Check before ordering

- **M.2 socket:** key B, 4.2 mm high, TE 2199230-3. The pins follow the manuals of the Fibocom modules
  FM150-NA and FM350-GL. For the FM101 only USB, SIM 1 and, on sister modules, SIM 2 were compared. Check supply, power switch, radio switch and
  reset against the FM101-GL hardware guide before you order.
- **Module variant:** sellers often write only "FM101-GL". Ask for the -00.
- **Power:** use a supply with 5 V and 3 A.
- Order code of the ESP32-S31 module: it must be the 3U version, with the antenna connector.
- Pin numbers and pad size of the eSIM chip you buy, against its datasheet.
- Rotations in `cpl.csv`: assembly houses count them differently.
- Impedances were calculated for 0.21 mm of FR-4, not simulated: antenna lines 0.35 mm (50 ohm),
  USB pair of the modem 0.25 mm with 0.2 mm gap (90 ohm). The autorouter drew the short Ethernet pairs without impedance control.
- The nano-SIM holders are hinged, not push-in trays. Card detection is not connected.

## License

Open source: MIT OR Apache-2.0, at your option, like the rest of the repository
(`LICENSE-MIT`, `LICENSE-APACHE`). This covers the board, the fabrication files and the
scripts. The footprint of the module is derived from Espressif's
[kicad-libraries](https://github.com/espressif/kicad-libraries) and stays under CC-BY-SA-4.0
with Espressif's exception for designs, see `THIRD_PARTY.md`.

# Listening to aircraft with Semtech LoRa chips

Receive only. An SX1302 LoRaWAN gateway on the roof receives light aircraft on 868 MHz (FLARM, ADS-L, OGN, FANET)
and LoRaWAN at the same time, with our own program. In 10 minutes it received 81 FLARM packets with a correct
checksum. FLARM content is encrypted and is not decrypted here; ADS-L, OGN and FANET (paragliders)
positions are decoded, but none has arrived yet. The FANET receiver was tested with packets that hold only the name "TEST".

On 1090 MHz the LoRa chips failed: an SX1262 on a Raspberry Pi Pico hears aircraft transponders there, 130 MHz
above its data sheet limit, but is about ten times too slow to read them. The gateway is deaf on 1090 MHz.

**Report with measurements, limits and restart plan: [semtech-aircraft.pdf](semtech-aircraft.pdf)**

| Path | What it is |
|---|---|
| `pico/` | Rust firmware for the Waveshare Pico-LoRa-SX1262: FLARM, ADS-L and OGN packets on 868.2 and 868.4 MHz, burst counter for any frequency up to 1300 MHz |
| `gateway/` | `iqcap`, raw samples from the SX1302 in a Dragino DLOS8N, with a script to evaluate them |
| `gateway/air868.*` | Program for the gateway: light aircraft and LoRaWAN at the same time, receive only. With `fanet`, the LoRa service receiver listens to FANET all day without interruption, and to its normal channel only at night (FLARM has two thirds of the time of the FSK receiver, ADS-L and OGN one sixth each); `fanet-always` only to FANET. Every change is a full reset of the chip (20 to 30 s without reception) |
| `gateway/fanetstart.c` | Starts the service receiver of the SX1302 directly on FANET; goes to `/usr/lib/air868/fanetstart.so`. Changing its registers while the chip runs made it deaf after a few changes, until the chip was reset |
| `gateway/build-fwd.sh` | Builds Dragino's `fwd` and the SX1302 library from their public source, with reception settings that can be changed |
| `gateway/gain.c` | Shows whether the automatic gain control of the SX1302 attenuates |
| `air/` | Rust program for the computer: checks and decodes the packets, writes them to MariaDB, compares them with public flight data, shows a report and a map of the reception, and answers a JSON API (`openapi.json`). Flights with 1090 MHz (ADS-B, from the Open Glider Network) are stored with their closest point, callsign, airline, registration and type. FLARM flights within 5 km are stored too, with the flag `missing` when we received nothing from them. Single packets are kept for 360 days, daily summaries for good (`condense.sql`) |
| `air/lora_airplain.sql` | The database schema; the service creates missing tables and columns when it starts |
| `air/register.py` | Fills the decoder tables (address to registration, callsign to airline) from [tar1090-db](https://github.com/wiedehopf/tar1090-db), once a week |
| `watch.py` | Logs both receivers for hours |
| `pico-overflight.csv` | Burst counts while an aircraft passed |
| `pico-1090.csv` | The burst counts, 10 s per run |

**Never send on 1030 or 1090 MHz, and never send FLARM, ADS-L or FANET packets with invented positions.** Collision
warning systems and pilots rely on them.

Thanks to [SoftRF](https://github.com/lyusupov/SoftRF) for the radio settings of the 868 MHz systems and to
[sx1302_hal](https://github.com/Lora-net/sx1302_hal) for the register names, and
to [fanet-stm32](https://github.com/3s1d/fanet-stm32) for the FANET protocol.

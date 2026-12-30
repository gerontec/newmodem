# Listening to aircraft with Semtech LoRa chips

Receive only. An SX1262 on a Raspberry Pi Pico hears aircraft transponders on 1090 MHz, 130 MHz above
its data sheet limit, and FLARM on 868 MHz. It cannot read the 1090 MHz packets: it is about ten times too
slow. An SX1302 LoRaWAN gateway can be tuned to 1090 MHz with our own program and delivers raw samples,
but is deaf there: while the Pico heard aircraft, it heard none.

**Report with measurements, limits and restart plan: [semtech-aircraft.pdf](semtech-aircraft.pdf)**

| Path | What it is |
|---|---|
| `pico/` | Rust firmware for the Waveshare Pico-LoRa-SX1262: FLARM, ADS-L and OGN packets on 868.2 and 868.4 MHz, burst counter for any frequency up to 1300 MHz |
| `gateway/` | `iqcap`, raw samples from the SX1302 in a Dragino DLOS8N, with a script to evaluate them |
| `watch.py` | Logs both receivers for hours |
| `pico-overflight.csv` | Burst counts while an aircraft passed |
| `pico-1090.csv` | The burst counts, 10 s per run |

**Never send on 1030 or 1090 MHz, and never send FLARM or ADS-L packets with invented positions.** Collision
warning systems and pilots rely on them.

Thanks to [SoftRF](https://github.com/lyusupov/SoftRF) for the radio settings of the 868 MHz systems and to
[sx1302_hal](https://github.com/Lora-net/sx1302_hal) for the register names.

# How far can the radio of the ESP32-S3 be tuned?

**Measured: 1844 to 2813 MHz, without a gap.** The chip is specified for 2412 to
2484 MHz (Wi-Fi) and 2402 to 2480 MHz (Bluetooth LE) only. All the rest,
DECT at 1.9 GHz and most LTE bands included, is a reserve that nobody guarantees.

Receive only, one board, one day at room temperature, December 2026.

![Two recordings of the ends of the range](tuning.png)

*Each row is a recording at one tuning. While the oscillator follows, a fixed
signal moves by 1 MHz from row to row. At the ends it stops: the oscillator is stuck.*

## The theory

The radio's frequency comes from a crystal of 40 MHz and a phase-locked loop:

    f = 40 MHz x (N + fraction) x D        D = 1, or 5/6 with the divider on

**Whole numbers alone are too coarse.** They would give a step every 40 MHz, or
every 33.3 MHz with the divider. So N needs a fractional part:

| Wanted | At the oscillator | N + fraction |
|---|---|---|
| 1889.6 MHz, middle of the DECT band | 2267.52 MHz (divider on) | 56.688 |
| 1900 MHz, upper end of the DECT band | 2280 MHz (divider on) | 57, by chance a whole number |
| 2403 MHz, the DECT-like link | 2403 MHz | 60.075 |
| 2475 MHz, the LTE-like link | 2475 MHz | 61.875 |

**What sets the limits is not N but the oscillator.** It is a coil with
capacitors, f = 1 / (2 pi sqrt(L C)), and the chip can switch and vary C only so
far. From that follow three predictions:

1. There is one lowest and one highest frequency of the oscillator, whatever N asks for.
2. The divider moves both ends by exactly 5/6.
3. The two ranges join without a gap if highest / lowest is more than 6/5.

## The measurement

There is no reliable lock signal, but the chip brings its own ruler: weak
harmonics of its crystal stand at multiples of 40 MHz. They were found at nearly
all of them from 1880 to 2800 MHz, and at none from 2840 MHz on. Where such a
line stops to move, the oscillator is stuck, and its place tells where.

| End | Divider | Stuck at | At the oscillator | N + fraction |
|---|---|---|---|---|
| Lower | on | 1844.4 MHz | 2213.3 MHz | 55.33 |
| Lower | off | 2213.3 MHz | **2213.3 MHz** | 55.33 |
| Upper | off | 2812.9 MHz | **2812.9 MHz** | 70.32 |
| Upper | on | 2344.1 MHz | 2812.9 MHz | 70.32 |

All three predictions hold. The lower end is the same with and without the
divider, to about 0.1 MHz. Highest / lowest is 1.271, more than 1.2, so the
ranges overlap from 2213 to 2344 MHz. By the formula, C changes by a factor of 1.62.

    divider on   |1844 ============ 2344|
    divider off            |2213 ================== 2813|

## What it does not say

- **These are the ends of the tuning, not of good reception.** Sensitivity,
  filters and the phase noise were not measured across the range.
- Another chip, or another temperature, will have slightly different ends. Stay
  some 10 MHz away from them.
- The upper end with the divider rests on one line whose place is known only
  up to multiples of 16 MHz, the sample rate. It fits the prediction; it is not a proof by itself.
- Whether the oscillator itself runs at this frequency or at a multiple of it is not
  published. The ratios are the same either way.
- It says nothing about transmitting outside 2.4 GHz, which was not tried.

The [esp-sdr project](https://github.com/ESPARGOS/esp-sdr/blob/main/docs/rx-controls.md)
found the 5/6 divider and received a test tone from 1850 to 2750 MHz, but not at
1800 or 2850 MHz. That agrees.

## Which signal to calibrate with

An error of the crystal shows in every frequency by the same proportion:
12.6 ppm are 24 kHz at 1890 MHz. To measure it, a transmitter is needed that
is always on and better than the crystal by far:

| Signal | Accuracy | Use |
|---|---|---|
| **LTE base station**, band 1, 3 (from 1845 MHz) or 7 | ±0.05 ppm for a wide area cell (3GPP TS 36.104, 6.5.1) | **Best choice**: always on, strong. `cells` does it. Use several cells of different operators |
| DECT base | up to ±50 kHz, about 26 ppm (EN 300 175-2) | Too inaccurate |
| Wi-Fi access point | up to ±20 ppm or so | Too inaccurate |
| GPS, 1575.42 MHz | far better than needed | Below the range; a GPS module's pulse per second at a pin would do |

This calibrates the frequency, not the level: the strength of a base station
at the antenna is not known. Levels need a signal generator with a known output.

## Repeating it

With the program `phone` on the board, orders over the serial port:

    sweep 1500 3300 5
    sweep 2195 2235 1 whole
    sweep 2320 2350 1 divided

First, last and step in MHz; `whole` holds the divider off, `divided` on. Each line
of the answer has 128 levels, 125 kHz apart, two hexadecimal digits each, in
half decibels below full scale. Source: `firmware/src/sweep.rs`. The recordings are
in [`data/`](data), and `plot.py` draws the picture from them.

Specified ranges: [ESP32-S3 datasheet v2.2](https://www.espressif.com/sites/default/files/documentation/esp32-s3_datasheet_en.pdf).

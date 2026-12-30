# Bluetooth music from an ESP32-S3

**An ESP32-S3 plays sound on an ordinary Bluetooth receiver.** The chip is
specified for Bluetooth LE only, but its radio is close enough to classic
Bluetooth that software can do the rest.

On 30 December 2026 an ESP32-S3 paired with a Pioneer X-HM36D, a mini hi-fi
system, and said "Bluetooth send is allowed for ESP32-S3 from law" on it. The
sound was heard. **Encryption tested successfully with the Pioneer:** the link
was encrypted (E0, 16-byte key) in all six runs.

The report with the measurements and how to repeat them is
[`esp32-s3-bluetooth.pdf`](esp32-s3-bluetooth.pdf).

| Six runs, each about 18 s of sound | |
|---|---|
| Audio packets sent, lost | 6014, 0 |
| Interruptions | 0 |
| Time to connect, pairing included | 5 to 15 s |
| Data rate of the sound (SBC) | 163 kbit/s at first, then 207 kbit/s |
| Load on the link, as the firmware reports it | 62 to 73 % |

The rate is enough for a stream of the quality of a 128 kbit/s MP3, after
converting it to SBC. Longer than half a minute has not been tried, nor has any
greater distance.

## Whose work this is

The Bluetooth stack is [BareTooth](https://github.com/pcider/baretooth) by
pcider and those it builds on. **Thank you!** It had played on an ESP32-S3 with
headphones before. New here are:

- [`sentence/peer-encryption.patch`](sentence/peer-encryption.patch), without
  which the Pioneer falls silent: it wants to ask for the encryption itself, and
  BareTooth asked first.
- [`sentence/`](sentence), a small program that plays one sound file on one
  device, whose address is in a settings file. It never connects to others.
- An independent start of a stack in Rust, see below.

## Do it yourself

You need an ESP32-S3 board, a USB cable, a Bluetooth speaker of your own,
ESP-IDF v5.5.5 (this version exactly), `ffmpeg`, and Python with `pyserial`.
Flashing replaces the program on the board.

```sh
cd BLUETOOTH/sentence
git clone https://github.com/pcider/baretooth.git
git -C baretooth checkout 6efd426c34957d4c662873194355afdb3bd2b27a
git -C baretooth apply ../peer-encryption.patch

cp config.example config      # then fill in the address of your speaker
./configure.sh

. ~/esp/esp-idf-v5.5.5/export.sh
idf.py -DSDKCONFIG_DEFAULTS="sdkconfig.defaults;sdkconfig.local" build
idf.py -p /dev/ttyACM0 flash
python3 log.py /dev/ttyACM0
```

Put the speaker in pairing mode before the last step. The output should have
these lines:

```
sentence: state: pairing
sentence: try 1: ESP_OK after 4985 ms
sentence: connect: state 5 ... encrypted 1 rate 44100 bitpool 23 ...
sentence: state: streaming
sentence: said: ... dropped 0 underruns 0 ...
```

| If this happens | Try this |
|---|---|
| `page ... unanswered` | Pairing mode on? No phone connected to the speaker? A few tries are normal, `TRIES` in `config` |
| `did not open the audio channel within 12 s` | The speaker may expect us to start the encryption: remove `CONFIG_SOFTBR_PEER_ENCRYPTION=y` from `sdkconfig.defaults` |
| Nothing at all for a minute after a failed try | Its Bluetooth module may have restarted; wait, or switch the speaker off and on |
| The board restarts again and again | `FLASH` in `config` must be the size your board has |

## The start in Rust

`firmware/src/bluetooth.rs`, `classic.rs` and `hop.rs` do classic Bluetooth with
the raw samples of the radio, without Espressif's Bluetooth controller. They
page a device, offer it a connection, and hold it:

| Step | Measured with the Pioneer |
|---|---|
| Page | Right address 433 answers to 9618 calls, wrong address 0 to 9652 |
| Time of the answer | 623 to 624 us after the call; 625 us is one time slot |
| Offer of a connection (FHS) | Right checksum: 43 of 45 answers went on. Wrong checksum: 0 of 100 |
| First packet inside the connection | Right offer: 7 answers in 3 runs. Wrong offer: 0 in 3 runs |
| Holding the connection | 51 s until the planned end, 1379 answers to 1853 questions |

It then read the name and the version of the device. **It has no pairing, no
encryption and no sound.** What stops it is the change of channel: it takes
620 us, a time slot is 625 us long. Bluetooth allows a connection to stay within
20 channels, which would fit into one tuning, but after switching to that the
Pioneer hardly answered; the reason is not known. BareTooth uses the chip's own
Bluetooth LE transmitter instead, which changes channels fast enough.

## Before you transmit

This is an experiment, not a product. The way the radio is used here is neither
supported by Espressif nor certified as a Bluetooth product, and the output
power was not measured. The band from 2400 to 2483.5 MHz needs no individual
licence in the EU, but the limits for equipment still apply. The spoken sentence
is a sentence, not legal advice. Use only devices of your own.

## Licence

`sentence/` is under the AGPL, version 3 or later, as BareTooth is
([LICENSE](sentence/LICENSE)). The Rust code is under the licences of this
repository.

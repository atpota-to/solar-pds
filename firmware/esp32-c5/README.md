<!-- What is in this folder. What is known about the chip is in docs/esp32-c5.md. -->

# Solar PDS on an ESP32-C5

A second version of Solar PDS, for a microcontroller without Linux. It has run in
Espressif's emulator and never on a board. What works, what does not and what was measured
is in [docs/esp32-c5.md](../../docs/esp32-c5.md).

| | |
| --- | --- |
| `run.py` | sets up, builds and boots it in the emulator |
| `trials.py` | checks the store on the card and the server against x86-64, and stops the store in the middle of writes |
| `versions.toml`, `python.txt` | the exact versions of ESP-IDF, the emulator and their tools |
| `main` | the part in C: the card, the files on it, Wi-Fi, and what SQLite and Rust miss |
| `app` | the part in Rust, with a workspace and a `Cargo.lock` of its own |

The card has a file `solarpds.txt` with lines of the form `name = value`. `job` says what
the firmware is to do, and `ssid` and `password` are the Wi-Fi network's.

The boards are LilyGO's T-Dongle-C5 and Seeed's XIAO ESP32-C5: `run.py --board`.

<!-- What is in this folder. What is known about the chip is in docs/esp32-c5.md. -->

# Solar PDS on an ESP32-C5

A second version of Solar PDS, for a microcontroller without Linux. It has run in
Espressif's emulator, and one board takes posts with it. What works, what does not and what was
measured is in [docs/esp32-c5.md](../../docs/esp32-c5.md).

| | |
| --- | --- |
| `run.py` | sets up, builds and boots it in the emulator |
| `trials.py` | checks the store on the card and the server against x86-64, stops both in the middle of writes, and has the server live in a small internet of its own, where it also makes its first account |
| `card.py` | moves a store from a computer to a card and back, and writes the settings |
| `test_card.py` | tests of `card.py`, with folders in place of cards |
| `test_files.c`, `test_files.h` | tests of the files on the card and the journal, on a computer, with errors and power cuts by chance: `trials.py files` |
| `test_sqlite.c` | the same with SQLite on top, and posts that must not be lost; `trials.py files` runs it too |
| `on_a_board.py` | tries a real board: how long writes take, and what is left when the plug is pulled |
| `display.py` | what stands in for the T-Dongle's display, LED and button in the emulator: `trials.py face` |
| `world.py` | the small internet: a time server, name servers, a PLC directory, a relay, an app |
| `far.py` | the far end of a board's own tunnel, in the program that Cloudflare runs such things with, and a way there that can be slow, silent or cut: `trials.py tunnel` |
| `versions.toml`, `python.txt` | the exact versions of ESP-IDF, the emulator and their tools |
| `sdkconfig.defaults`, `partitions.csv` | what ESP-IDF is told, and how the flash is divided |
| `main` | the part in C: the card, the journal and the files on it, the display, Wi-Fi, and what SQLite and Rust miss |
| `app` | the part in Rust, with a workspace and a `Cargo.lock` of its own. The face on the screen is `face.rs`, and when it is shown is `show.rs`. Which Wi-Fi network is joined is `which.rs`. The setup with a phone is `portal.rs`, with its page in `setup.rs`, the code on the screen in `code.rs`, and what it does to `solarpds.txt` in `rewrite.rs`. The board's own tunnel is `tunnel.rs`, and what goes through it `frames.rs`. The account that a board makes by itself is `first.rs` |

The boards are LilyGO's T-Dongle-C5 and Seeed's XIAO ESP32-C5: `run.py --board`.

[How to try it on a board](../../docs/esp32-c5.md#trying-it-on-a-board), and [how to live with
one that has no command line](../../docs/esp32-c5.md#living-without-a-command-line), are in the
same document. So are the settings.

Only `build/firmware.bin` is for a board. The one in `build/tests-only` trusts a certificate
authority whose key everybody has.

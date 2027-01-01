// What the C parts of the firmware have of each other, and what Rust calls. The same
// functions are declared again in `app/src/board.rs`: keep the two alike.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"

// Where the card's files are.
#define CARD "/card"

// What has gone to and from the card since the start.
struct solarpds_card_use {
    uint32_t reads; // times the card was asked for something
    uint32_t sectors_read;
    uint32_t writes;
    uint32_t sectors_written;
    uint32_t megabytes; // how large it is
    uint32_t khz;       // and how fast its clock
};

// Free heap, in bytes: now, at its lowest since the start, and the largest piece of it.
// The lowest is each region's own, added up, so it can be less than was ever true at once.
struct solarpds_heap {
    uint32_t free;
    uint32_t lowest;
    uint32_t largest;
};

esp_err_t solarpds_card_start(void);
esp_err_t solarpds_card_read(uint8_t *to, uint32_t sector, unsigned count);
esp_err_t solarpds_card_write(const uint8_t *from, uint32_t sector, unsigned count);
uint32_t solarpds_card_sectors(void);
// The file system on the card, with its journal.
esp_err_t solarpds_volume_start(void);
// Whether FatFs can be asked to write. If not it must not be: it would go on trying, and read
// nothing until that is done.
esp_err_t solarpds_volume_ready(void);
// Keeps a sector of a file that the card did not take, until it does: see `volume.c`. Not if
// there is no memory for it. The other one says whether any are kept.
bool solarpds_volume_owe(const uint8_t *bytes, uint32_t sector);
bool solarpds_volume_owes(void);
// What FatFs does to its folders from the first of these to the second is one change: after a
// cut either all of it is there or nothing. It is for a few sectors, and for whoever has locked
// out all others. In place of the second, or after it if it fails, the third has all of it
// forgotten, and says whether it was too much for one change. That takes a journal, and the last
// says whether the card has one: without it, what was written of a change stays.
esp_err_t solarpds_volume_hold(void);
esp_err_t solarpds_volume_release(void);
bool solarpds_volume_undo(void);
bool solarpds_volume_undoes(void);
esp_err_t solarpds_files_start(const char *at);
// Waits until whoever has the card is done with it, and lets nobody have it again.
void solarpds_files_end(void);
// Who may write to the log of a store from now on: see `empty_log` in `app/src/serve.rs`. Whoever
// may not gets the error `EROFS`.
enum solarpds_who { EVERYBODY, ONLY_ME, NOBODY };
void solarpds_files_log_for(enum solarpds_who who);
// Writes anew the sector of a store, or of its log, that a cut has left so that the card cannot
// read it, if nothing can be lost by that. Whether it did, and SQLite is to be asked again.
bool solarpds_mend(const char *database);
void solarpds_card_use(struct solarpds_card_use *out);
// For a test: as this many sectors more are written, leaves the last of them in one of these
// ways, says `CUT` and stops all writing for good.
enum solarpds_left { LEFT_AS_IT_WAS, LEFT_AS_NOISE, LEFT_TORN };
void solarpds_card_cut_after(uint32_t sectors, int left);
// For a test: one in this many of the card's commands to read or write fails, and with it this
// many after it.
void solarpds_card_fail(uint32_t one_in, uint32_t times);
// For a test: for this long the card takes no writes.
void solarpds_card_refuse(uint32_t seconds);
// For a test: the card cannot read this sector until it is written again.
void solarpds_card_unread(uint32_t sector);

// An access point that was seen.
struct solarpds_seen {
    uint8_t name[33]; // with a zero after it. None if it does not say its name
    uint8_t bssid[6];
    uint8_t channel;
    int8_t signal; // in dBm
    bool fits;     // whether it has WPA2 or WPA3 and a password, so that the board could join it
};

// Starts the radio, which is in no network then. Before all others that are about it.
int solarpds_wifi_start(void);
// Leaves the network that it is in, if any, and looks at what there is, for so many at most, the
// strongest first. Returns how many.
int solarpds_wifi_look(struct solarpds_seen *out, int most);
// Tries once to join a network, and waits for an address: 0 if it has one by then. If `at` has a
// channel, at this access point, and else at the strongest. Then `at` says which that is. Below
// 256 what it returns is one of ESP-IDF's reasons for being cut off, and else one of its errors:
// `ESP_ERR_NOT_FOUND` if it was let in and got no address.
int solarpds_wifi_join(const char *ssid, const char *password, struct solarpds_seen *at,
                       uint32_t wait_ms);
// Waits until the network is lost, for so many ms at most or for ever with `UINT32_MAX`. 1 if it
// is, 2 if somebody says that it is of no use, and else 0: the time is over, or the board has got
// another address.
int solarpds_wifi_wait(uint32_t wait_ms);
// Says that. It counts for the network that the board is in, and is forgotten if it joins another.
void solarpds_wifi_no_use(void);
void solarpds_wifi_leave(void);
// The board's address. Whether it has one.
bool solarpds_wifi_address(uint8_t ip[4]);
// Has the radio stay awake between two packets, or sleep as it does by itself. Asleep it hears of
// what comes only with the access point's next sign, which is a tenth of a second and more. And
// Espressif promises true random numbers only while it is awake.
void solarpds_wifi_awake(bool yes);
// Opens an access point of the board's own, at this address, in place of being in a network. For
// good, until the chip starts again.
int solarpds_wifi_open(const char *ssid, const char *password, const uint8_t ip[4]);
// Whether somebody is in it who knew the password.
bool solarpds_wifi_has_guest(void);
void solarpds_heap(struct solarpds_heap *on_chip, struct solarpds_heap *outside);
// How much of this thread's stack has never been used.
uint32_t solarpds_stack_left(void);
int solarpds_set_clock(int64_t unix_seconds);
// Makes `/etc` and `/proc`, with the few files there that the crates read.
esp_err_t solarpds_system_start(void);
// Sets the time of day by what this NTP server says, and again every hour from then on. Waits
// this long for an answer: 0 if one came. The server is the one of the first call, and is asked
// at once by each.
int solarpds_ask_time(const char *server, uint32_t wait_ms);
// Sets the time of day by what somebody else says, as long as no time server has answered. Whether
// it was set: not if that was long ago.
bool solarpds_time_said(int64_t unix_seconds);
// For a test: how many files are open, how many sockets, and how many connections lwIP has, with
// those that are over and keep their place for a while.
void solarpds_open(uint32_t *files, uint32_t *sockets, uint32_t *connections);
// Has the chip run slower from now on while it has nothing to do, and sleep as well if `sleep`.
// It stays in the network. 0 if that is so.
int solarpds_save_power(bool sleep);
// Why the chip started: the power came or anything else, something was wrong, somebody wants the
// setup, that was shut and not done, something was wrong after that, or it was done.
enum solarpds_start { POWER, ANEW, SETUP, SETUP_SHUT, ANEW_AND_SHUT, AFTER_SETUP };
enum solarpds_start solarpds_started_for(void);
// Starts the chip again since something is wrong, after a while and not while the button is down.
void solarpds_restart(void);
// Starts it again at once, for this. What is being written to the card is finished first, and then it
// waits until the button is up: on this chip that is also the one that says, while the chip starts,
// that it is to wait for another program.
void solarpds_restart_for(enum solarpds_start what);

// The T-Dongle's display and coloured LED: `display.c`. For a board that has neither, these do
// nothing, and the one that starts them gives the error `ESP_ERR_NOT_SUPPORTED`.
//
// The first has the display take nothing that goes to the card, and puts it and the LED out.
void solarpds_display_quiet(void);
// Gets ready to wait, and if `screen` starts the display and the button. If `round`, pictures are
// shown the other way up. The card has to have been started, since the display is on the same wires.
esp_err_t solarpds_face_start(bool screen, bool round);
// Has the display show this: 160 pixels by 80, two bytes each. It is lit from then on, until the
// other one puts it out and to sleep.
esp_err_t solarpds_screen_show(const uint8_t *picture);
void solarpds_screen_dark(void);
void solarpds_led(bool on);
// Waits for news, so many ms at most, or for ever with `UINT32_MAX`, and returns what there was
// since the last time. It can return early with none. Whoever has news calls the other one.
enum solarpds_news { NEWS_BUTTON = 1, NEWS_SAID = 2, NEWS_STORE = 4 };
uint32_t solarpds_wait(uint32_t ms);
void solarpds_news(uint32_t of);
// Whether the button is down now. Never on a board without one, or before it was started.
bool solarpds_button_is_down(void);

// Rust's side: `app/src/lib.rs`. It is told what is wrong if the card cannot be used, and shows
// that for as long as there is until the chip starts again.
void solarpds_main(const char *wrong);

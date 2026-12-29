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
// What FatFs does to its folders from the first of these to the second is one change: after a
// cut either all of it is there or nothing. It is for a few sectors, and for whoever has locked
// out all others. In place of the second, or after it if it fails, the third has all of it
// forgotten.
esp_err_t solarpds_volume_hold(void);
esp_err_t solarpds_volume_release(void);
void solarpds_volume_undo(void);
esp_err_t solarpds_files_start(const char *at);
void solarpds_card_use(struct solarpds_card_use *out);
// For a test: as this many sectors more are written, leaves the last of them in one of these
// ways, says `CUT` and stops all writing for good.
enum solarpds_left { LEFT_AS_IT_WAS, LEFT_AS_NOISE, LEFT_TORN };
void solarpds_card_cut_after(uint32_t sectors, int left);
// For a test: one in this many of the card's commands to read or write fails, and with it this
// many after it.
void solarpds_card_fail(uint32_t one_in, uint32_t times);

// Joins the network and waits for an address, which goes in `ip`. 0 if it has one.
int solarpds_wifi_join(const char *ssid, const char *password, uint32_t wait_ms, uint8_t ip[4]);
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
// Has the chip run slower from now on while it has nothing to do, and sleep as well if `sleep`.
// It stays in the network. 0 if that is so.
int solarpds_save_power(bool sleep);
// Starts the chip again, after a while.
void solarpds_restart(void);

// Rust's side: `app/src/lib.rs`.
void solarpds_main(void);

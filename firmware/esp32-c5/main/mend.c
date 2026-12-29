// Has a store opened again whose last write was cut off, on a card that cannot read what it was
// writing.
//
// Some cards give an error for the sector at which the power went, until it is written again.
// SQLite is ready for noise there: the end of its log has checksums, and whatever they do not
// fit is no part of it. But it takes an error for an error, and does not open the store. Then
// this writes zeros there, if nothing can be lost by that:
//
// - in the log, if no commit comes after it. Then it was not a part of one yet, or of the last,
//   if the card has lost it since for another reason. SQLite takes the log to end before it;
// - at the beginning of the log, if there is nothing after it: SQLite was about to begin one;
// - at the beginning of the database, if the log has that page. It is written from there, and
//   SQLite reads it from there until that was done.
//
// What else cannot be read is damage, and is left as it is. SQLite reads all other pages that
// it was writing to the database from the log by itself, and does that again.

#include <fcntl.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "solarpds.h"

#define SECTOR 512
#define PAGES 4096 // read at once
#define HEAD 32    // of the log, and the same of each page in it, which comes after its own
#define PAGE_HEAD 24

static uint8_t bytes[PAGES];

// Reads a sector or less of a file, and tries for a second and more: what could be read is not
// to be taken for spoilt because the card was busy.
static bool reads(int fd, void *to, size_t size, off_t at)
{
    for (int tries = 0; tries < 20; tries++) {
        if (tries) {
            usleep(50000);
        }
        if (pread(fd, to, size, at) == (ssize_t)size) {
            return true;
        }
    }
    return false;
}

// Writes zeros to a sector, unless the card can read it by now.
static bool write_anew(int fd, off_t at, const char *what)
{
    static const uint8_t zeros[SECTOR];
    if (reads(fd, bytes, SECTOR, at)) {
        return true;
    }
    if (pwrite(fd, zeros, SECTOR, at) != SECTOR || fsync(fd) != 0) {
        return false;
    }
    printf("the store: sector %ld of its %s could not be read, and is written anew\n",
           (long)(at / SECTOR), what);
    return true;
}

// The first sector of the file that cannot be read, or -1.
static off_t first_unread(int fd, off_t size)
{
    for (off_t at = 0; at + SECTOR <= size; at += PAGES) {
        if (pread(fd, bytes, PAGES, at) == PAGES) {
            continue;
        }
        for (off_t sector = at; sector < at + PAGES && sector + SECTOR <= size; sector += SECTOR) {
            if (!reads(fd, bytes, SECTOR, sector)) {
                return sector;
            }
        }
    }
    return -1;
}

static bool is_empty_from(int fd, off_t at, off_t size)
{
    for (; at + SECTOR <= size; at += SECTOR) {
        if (!reads(fd, bytes, SECTOR, at)) {
            return false;
        }
        for (int n = 0; n < SECTOR; n++) {
            if (bytes[n]) {
                return false;
            }
        }
    }
    return true;
}

static uint32_t number(const uint8_t *at)
{
    return (uint32_t)at[0] << 24 | at[1] << 16 | at[2] << 8 | at[3];
}

// Whether the log has the first page of the database, or a commit whose last page begins at
// `from` or after it. If that cannot be told, there is one. `head` is the log's own: the size of
// a page, and two numbers that are new each time that SQLite begins with the log again.
static bool has_page(int fd, off_t size, const uint8_t *head, bool first, off_t from)
{
    uint32_t page = number(head + 8);
    if (page < SECTOR || page > 65536) {
        return !first;
    }
    uint8_t its[PAGE_HEAD];
    for (off_t at = HEAD; at + PAGE_HEAD + (off_t)page <= size; at += PAGE_HEAD + page) {
        if (at < from) {
            continue;
        }
        if (!reads(fd, its, sizeof its, at)) {
            return !first;
        }
        if (memcmp(its + 8, head + 16, 8) == 0 && (first ? number(its) == 1 : number(its + 4))) {
            return true;
        }
    }
    return false;
}

bool solarpds_mend(const char *database)
{
    char name[100];
    uint8_t head[HEAD] = {0};
    struct stat about = {0};
    bool mended = false;
    snprintf(name, sizeof name, "%s-wal", database);
    int log = open(name, O_RDWR), fd = open(database, O_RDWR);
    if (log >= 0 && fd >= 0 && fstat(log, &about) == 0) {
        off_t size = about.st_size, bad = first_unread(log, size);
        if (bad == 0) {
            mended = is_empty_from(log, SECTOR, size) && write_anew(log, 0, "log");
        } else if (bad > 0 && reads(log, head, HEAD, 0)) {
            mended = !has_page(log, size, head, false, bad + SECTOR)
                     && write_anew(log, bad, "log");
        } else if (bad < 0 && size >= HEAD && !reads(fd, bytes, SECTOR, 0)) {
            mended = reads(log, head, HEAD, 0) && has_page(log, size, head, true, 0)
                     && write_anew(fd, 0, "database");
        }
    }
    if (log >= 0) {
        close(log);
    }
    if (fd >= 0) {
        close(fd);
    }
    return mended;
}

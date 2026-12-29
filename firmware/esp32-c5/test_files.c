// Tests of the card's file system (`main/files.c`, `main/volume.c`) on a computer: with the
// FatFs of ESP-IDF, on a card that is an image in memory.
//
//     test_files IMAGE FIRST HOW_MANY
//     test_files IMAGE folder SECTORS KIND
//     test_files IMAGE start
//
// IMAGE is an empty card. For each number from FIRST on it begins with that and does a few
// thousand things with nine names, by chance but the same for the same number. Now and then a
// command to the card fails for good, which it does on the chip after three tries, or the power
// goes in the middle of a write, or both. Then the card is started again, as by the chip, where
// both can happen as well. In the end every file has to have what was last written and synced,
// whatever failed: a name has what it had or what it was to have, and `fsck.fat` finds nothing
// that does harm. And a card that takes no more writes, from the start or from the middle of
// something on, can be read, all of it.
//
// `folder` makes a folder with files, and the power goes that many sectors after it has begun
// to make one more. `start` has the chip start with that. What comes between is up to whoever
// runs this.
//
// `trials.py files` builds and runs it. The emulator would take days for as many cases.

#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdbool.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

#include "test_files.h"

#include "main/solarpds.h"

#define SECTOR 512
#define LARGEST (3 << 20)
#define TURNS 20  // starts of one card
#define STEPS 600 // things done in each
#define CUT 9     // how a turn ends if the power goes

// The card and the few things that are missing.

static uint8_t *disk;
static uint32_t sectors;
static uint32_t first_file; // the sector after the journal and the tables
static const esp_vfs_fs_ops_t *fs;
static long cut_after = -1; // sectors still written before the power goes; -1 for never
static int left;            // and how it leaves the last one: an `enum solarpds_left`
static double fails;        // how probable it is that a command fails
TaskHandle_t task;
// If not -1: so many changes still go to the journal, then so many fail, and then the power goes
// after so many sectors.
static int journal_works = -1, journal_fails, cut_then;
static int in_a_row;        // and how many of the next do
static int most_in_a_row = 4;
static double refused;      // how probable it is that a change does not get into the journal
static bool refuses;        // whether it takes no writes at all
static long refuse_after = -1; // writes that it still takes before that; -1 for never

static struct model *model;
static uint32_t *dead; // a sector that cannot be read until it is written again, or 0

static bool by_chance(int one_in) { return rand() % one_in == 0; }

static bool journal_failing(void)
{
    if (fails > 0 && rand() < refused * RAND_MAX) {
        return true;
    }
    if (fails > 0 && journal_works >= 0 && --journal_works < 0) {
        cut_after = cut_then;
        journal_works = --journal_fails > 0 ? 0 : -1;
        return true;
    }
    return false;
}

static bool failing(void)
{
    if (in_a_row) {
        in_a_row--;
        return true;
    }
    if (fails > 0 && rand() < fails * RAND_MAX) {
        in_a_row = rand() % most_in_a_row;
        return true;
    }
    return false;
}

esp_err_t solarpds_card_read(uint8_t *to, uint32_t sector, unsigned count)
{
    if (failing() || (uint64_t)sector + count > sectors
        || (*dead && *dead >= sector && *dead - sector < count)) {
        return ESP_FAIL;
    }
    memcpy(to, disk + (size_t)sector * SECTOR, (size_t)count * SECTOR);
    return ESP_OK;
}

// Leaves a sector as a cut can: as it was, as noise, or with its beginning written and noise or
// erased flash after that.
static void spoil(uint8_t *at, const uint8_t *with, int how)
{
    size_t good = how == LEFT_TORN ? 32 * (1 + rand() % 15) : 0;
    int rest = how == LEFT_TORN ? rand() % 3 : 0;
    if (how == LEFT_AS_IT_WAS) {
        return;
    }
    memcpy(at, with, good);
    for (size_t byte = good; byte < SECTOR; byte++) {
        at[byte] = rest == 1 ? 0xff : rest == 2 ? 0 : rand();
    }
}

esp_err_t solarpds_card_write(const uint8_t *from, uint32_t sector, unsigned count)
{
    if (refuse_after >= 0 && refuse_after-- == 0) {
        refuses = true;
    }
    if (refuses || (uint64_t)sector + count > sectors) {
        return ESP_FAIL;
    }
    // One that fails can have written some of it, or all.
    bool fails_now = failing() || (sector == 16 && count > 1 && journal_failing());
    unsigned before = fails_now ? rand() % (count + 1) : count;
    for (unsigned n = 0; n < before; n++) {
        uint8_t *at = disk + (size_t)(sector + n) * SECTOR;
        if (cut_after >= 0 && cut_after-- == 0) {
            spoil(at, from + n * SECTOR, left);
            if (sector + n < first_file && by_chance(3)) {
                *dead = sector + n;
            }
            fflush(stdout);
            _exit(CUT);
        }
        memcpy(at, from + n * SECTOR, SECTOR);
        *dead = *dead == sector + n ? 0 : *dead;
    }
    if (before < count && sector + before < first_file && by_chance(2)) {
        spoil(disk + (size_t)(sector + before) * SECTOR, from + before * SECTOR, 1 + rand() % 2);
    }
    return fails_now ? ESP_FAIL : ESP_OK;
}

uint32_t solarpds_card_sectors(void) { return sectors; }

uint32_t esp_rom_crc32_le(uint32_t crc, const uint8_t *from, uint32_t size)
{
    static uint32_t table[256];
    for (uint32_t n = 0; !table[255] && n < 256; n++) {
        table[n] = n;
        for (int bit = 0; bit < 8; bit++) {
            table[n] = table[n] & 1 ? table[n] >> 1 ^ 0xedb88320 : table[n] >> 1;
        }
    }
    crc = ~crc;
    while (size--) {
        crc = table[(crc ^ *from++) & 255] ^ crc >> 8;
    }
    return ~crc;
}

esp_err_t esp_vfs_register_fs(const char *at, const esp_vfs_fs_ops_t *ops, int flags, void *ctx)
{
    fs = ops;
    return ESP_OK;
}

void *ff_memalloc(unsigned size) { return malloc(size); }
void ff_memfree(void *what) { free(what); }
int ff_mutex_create(int volume) { return 1; }
void ff_mutex_delete(int volume) {}
int ff_mutex_take(int volume) { return 1; }
void ff_mutex_give(int volume) {}

// What the files should be, which outlives the turns.

#define NAMES 9
#define FILES 24
#define NONE -1

static const char *const names[NAMES] = {
    "/a", "/b", "/c", "/d1/a long name, which takes several entries", "/d1/did:plc:abc",
    "/d2/another long name of more than one", "/d2/q",
    // These two grow by a megabyte at a time.
    "/d1/x.db", "/d2/y.db",
};

struct range { int from, to; };
static const struct range NOWHERE = {1 << 30, 0};

struct file {
    bool used;
    int open; // how many have it open
    int size;
    int synced;            // its size at the last `fsync`
    struct range written;  // since then: after a cut nobody knows what is there
    struct range unknown;  // since a write to it has failed
    uint8_t data[LARGEST];
};

struct model {
    int file[NAMES]; // which of the files has the name, or NONE
    // What the card may have as well, after something has failed, until all that waits has been
    // written: this file, or none though there is one or the other way round.
    int maybe[NAMES];
    bool loose[NAMES];
    struct file files[FILES];
    // What was being done when the power went. Then it is right if it was done, or if not.
    enum { NOTHING, OPENING, RENAMING, DELETING } doing;
    int from, to;     // the names
    int had, to_be;   // what `to` had, and the file that `from` or a new name is of
    char what[200];
    bool spoils; // whether a cut leaves its sector as something else than it was
    bool all_synced;    // whether the turn came to its end, and without failures
    uint32_t dead;
};

static struct { int fd, file; bool writes; } opened[8];
static unsigned number;
static uint8_t bytes[LARGEST];

static void __attribute__((noreturn, format(printf, 1, 2))) wrong(const char *what, ...)
{
    va_list more;
    printf("card %u, turn %u, while doing `%s`: ", number / TURNS, number % TURNS, model->what);
    va_start(more, what);
    vprintf(what, more);
    va_end(more);
    printf("\n");
    fflush(stdout);
    _exit(1);
}

// Whether what has just failed may: the card fails at times, or is full.
static bool may_fail(void)
{
    return errno == ENOSPC || ((fails > 0 || refuses) && errno == EIO);
}

static void __attribute__((format(printf, 1, 2))) doing(const char *what, ...)
{
    va_list more;
    va_start(more, what);
    vsnprintf(model->what, sizeof model->what, what, more);
    va_end(more);
}

static void widen(struct range *range, int from, int to)
{
    range->from = from < range->from ? from : range->from;
    range->to = to > range->to ? to : range->to;
}

static int new_file(void)
{
    for (int n = 0; n < FILES; n++) {
        struct file *file = &model->files[n];
        if (!file->used) {
            file->used = true;
            file->open = file->size = file->synced = 0;
            file->written = file->unknown = NOWHERE;
            return n;
        }
    }
    return NONE;
}

// Forgets a file that has no name and that nobody has open.
static void let_go(int file)
{
    for (int name = 0; name < NAMES; name++) {
        if (model->file[name] == file || model->maybe[name] == file) {
            return;
        }
    }
    if (file != NONE && !model->files[file].open) {
        model->files[file].used = false;
    }
}

static int name_of(int file)
{
    for (int name = 0; name < NAMES; name++) {
        if (model->file[name] == file) {
            return name;
        }
    }
    return NONE;
}

static int size_on_card(const char *path)
{
    struct stat about;
    return fs->dir->stat_p(0, path, &about) ? NONE : (int)about.st_size;
}

static int size_open(int fd)
{
    struct stat about;
    if (fs->fstat_p(0, fd, &about)) {
        wrong("an open file has no size");
    }
    return about.st_size;
}

// The first byte in [from, to) that is not what the file should have, or NONE.
static int differs(const struct file *file, const uint8_t *has, int from, int to)
{
    for (int at = from; at < to; at++) {
        bool known = at < file->unknown.from || at >= file->unknown.to;
        if (known && has[at - from] != file->data[at]) {
            return at;
        }
    }
    return NONE;
}

// Reads a file by its name into `bytes`. Its size, or NONE if there is none.
static int read_all(const char *path)
{
    int size = size_on_card(path), at = 0;
    if (size == NONE) {
        return NONE;
    }
    int fd = fs->open_p(0, path, O_RDONLY, 0);
    while (fd >= 0 && at < size) {
        ssize_t got = fs->pread_p(0, fd, bytes + at, size - at, at);
        if (got <= 0) {
            break;
        }
        at += got;
    }
    if (fd < 0 || at < size) {
        wrong("%s cannot be read at %d of %d", path, at, size);
    }
    fs->close_p(0, fd);
    return size;
}

// Whether a name has just what this file is to have, or nobody the name if it is NONE.
static bool has(int name, int which)
{
    int size = read_all(names[name]);
    if (which == NONE || size == NONE) {
        return which == NONE && size == NONE;
    }
    const struct file *file = &model->files[which];
    return size == file->size && differs(file, bytes, 0, size) == NONE;
}

// The same after a cut: what was not synced may be there or not, and all else has to be. Only
// what is in one sector with it can be spoilt as well. SQLite knows that and has it twice.
static bool still_has(int name, int which)
{
    int size = read_all(names[name]);
    if (which == NONE || size == NONE) {
        return which == NONE && size == NONE;
    }
    const struct file *file = &model->files[which];
    if (file->written.to == 0) {
        return size == file->size && differs(file, bytes, 0, size) == NONE;
    }
    int around = model->spoils ? SECTOR : 1;
    int first = file->written.from / around * around;
    int sure = first < file->synced ? first : file->synced;
    if (size < sure || differs(file, bytes, 0, sure) != NONE) {
        return false;
    }
    int after = file->written.to + around - 1;
    after -= after % around;
    return after >= file->synced
           || (size >= file->synced && differs(file, bytes + after, after, file->synced) == NONE);
}

static bool is_empty(int name) { return size_on_card(names[name]) == 0; }

// All that waited has been written: the card has what the files are said to have.
static void all_written(void)
{
    for (int name = 0; name < NAMES; name++) {
        int file = model->maybe[name];
        model->maybe[name] = NONE;
        model->loose[name] = false;
        let_go(file);
    }
}

// Nothing fails while things are looked at.
static void pause_faults(bool on)
{
    static double before;
    static long cut_before;
    if (on) {
        before = fails;
        cut_before = cut_after;
        fails = in_a_row = 0;
        cut_after = -1;
    } else {
        fails = before;
        cut_after = cut_before;
    }
}

// The card works for a moment, and has done what it was behind with.
static void catch_up(void)
{
    pause_faults(true);
    int fd = fs->open_p(0, "/works", O_RDWR | O_CREAT, 0);
    if (fd < 0 ? errno != ENOSPC : fs->close_p(0, fd) || fs->dir->unlink_p(0, "/works")) {
        wrong("the card works again, and is not used: %s", strerror(errno));
    }
    if (fd >= 0) {
        all_written();
    }
    pause_faults(false);
}

// What somebody with a file open, or none, may do. Each leaves in `model` what should be.

static void open_one(int slot, int name)
{
    int was = model->file[name], fresh = NONE;
    bool writes = !by_chance(4), makes = writes && by_chance(2), empties = writes && by_chance(3);
    bool only_new = makes && by_chance(8);
    if (was == NONE && makes && (fresh = new_file()) == NONE) {
        return;
    }
    doing("open %s%s%s%s", names[name], makes ? ", make" : "", empties ? ", empty" : "",
          only_new ? ", only new" : "");
    model->to = name;
    model->to_be = fresh;
    model->doing = OPENING;
    if (was != NONE && empties && !only_new) {
        widen(&model->files[was].written, 0, 1 << 30);
    }
    int fd = fs->open_p(0, names[name], (writes ? O_RDWR : O_RDONLY) | (makes ? O_CREAT : 0)
                        | (empties ? O_TRUNC : 0) | (only_new ? O_EXCL : 0), 0);
    if (fd < 0) {
        bool right = (was == NONE && !makes && errno == ENOENT)
                     || (was != NONE && only_new && errno == EEXIST);
        if (!right && !may_fail()) {
            wrong("%s", strerror(errno));
        }
        if (!right) {
            pause_faults(true);
            int size = size_on_card(names[name]);
            model->loose[name] |= was == NONE;
            if (was == NONE && size > 0) {
                wrong("it failed, and something is there");
            } else if (was == NONE && size == 0 && fresh != NONE) {
                model->file[name] = fresh;
                fresh = NONE;
            } else if (was != NONE) {
                struct file *file = &model->files[was];
                if (size == NONE || size > file->size || (size < file->size && !empties)) {
                    wrong("it failed, and has %d bytes of %d", size, file->size);
                }
                file->size = size;
            }
            pause_faults(false);
        }
        if (fresh != NONE) {
            model->files[fresh].used = false;
        }
    } else {
        if (was == NONE ? !makes : only_new) {
            wrong("it should have been refused");
        }
        int which = was == NONE ? fresh : was;
        struct file *file = &model->files[which];
        model->file[name] = which;
        if (was == NONE) {
            all_written();
        }
        if (empties) {
            file->size = file->synced = 0;
            file->unknown = NOWHERE;
        }
        file->open++;
        opened[slot].fd = fd;
        opened[slot].file = which;
        opened[slot].writes = writes;
    }
    model->doing = NOTHING;
}

static void close_one(int slot)
{
    int which = opened[slot].file, name = name_of(which);
    struct file *file = &model->files[which];
    doing("close file %d", which);
    int failed = fs->close_p(0, opened[slot].fd);
    opened[slot].fd = NONE;
    file->open--;
    if (failed && !may_fail()) {
        wrong("%s", strerror(errno));
    }
    if (failed && file->written.to) {
        if (name != NONE) {
            pause_faults(true);
            int size = size_on_card(names[name]);
            if (size == NONE
                || (size < file->size && size < file->synced && size < file->written.from)) {
                wrong("it failed, and has %d bytes of %d", size, file->size);
            }
            file->size = size;
            pause_faults(false);
        }
    }
    let_go(which);
}

// How long a file is made that has to have `size` bytes, as `length_for` in `main/files.c`.
static int length_of(int which, int size)
{
    int name = name_of(which);
    bool grows = name != NONE && strstr(names[name], ".db") && size > 0;
    return grows ? (size + (1 << 20) - 1) >> 20 << 20 : size;
}

// A file has another size after something failed: somewhere between two.
static void resized(struct file *file, int fd, int least, int most)
{
    int size = size_open(fd);
    if (size < least || size > most) {
        wrong("it failed, and has %d bytes, not between %d and %d", size, least, most);
    }
    if (size > file->size) {
        memset(file->data + file->size, 0, size - file->size);
    }
    file->size = size;
}

static void write_at(int slot, int at, int count)
{
    int which = opened[slot].file, fd = opened[slot].fd;
    struct file *file = &model->files[which];
    if (at + count > LARGEST - (1 << 20)) {
        return;
    }
    static unsigned writes;
    writes++;
    for (int n = 0; n < count; n++) {
        bytes[n] = n % 251 ^ writes;
    }
    doing("write %d at %d of file %d, of %d", count, at, which, file->size);
    int was = file->size, end = at + count > was ? length_of(which, at + count) : was;
    int from = at < was ? at : was;
    widen(&file->written, from, end > was ? 1 << 30 : at + count);
    ssize_t put = fs->pwrite_p(0, fd, bytes, count, at);
    if (put < 0 && !may_fail()) {
        wrong("%s", strerror(errno));
    }
    if (put == count) {
        if (end > at + count && size_open(fd) < end && number / TURNS % 2) {
            // There is no room for all that it was to grow by.
            end = size_open(fd);
            if (end < at + count) {
                wrong("it has %d bytes", end);
            }
        }
        if (end > was) {
            memset(file->data + was, 0, end - was);
        }
        memcpy(file->data + at, bytes, count);
        file->size = end;
        return;
    }
    if (put >= 0 && fails == 0 && !refuses
        && (fs->pwrite_p(0, fd, bytes + put, count - put, at + put) >= 0 || errno != ENOSPC)) {
        wrong("only %zd were written", put);
    }
    resized(file, fd, was, end);
    widen(&file->unknown, from, at + count > file->size ? at + count : file->size);
}

static void write_one(int slot)
{
    int size = model->files[opened[slot].file].size;
    int count = 1 + rand() % (by_chance(3) ? 1 + rand() % 400000 : 5000);
    write_at(slot, !by_chance(3) ? rand() % (size + 1) : by_chance(4) ? rand() % LARGEST : size,
             count);
}

static void read_some(int slot)
{
    const struct file *file = &model->files[opened[slot].file];
    int count = 1 + rand() % (by_chance(3) ? 300000 : 5000), at = rand() % (file->size + 10);
    doing("read %d at %d of file %d, of %d", count, at, opened[slot].file, file->size);
    int there = file->size - at < 0 ? 0 : file->size - at, most = count < there ? count : there;
    ssize_t got = fs->pread_p(0, opened[slot].fd, bytes, count, at);
    if (got > most || (got < most && fails == 0)) {
        wrong("%zd were read", got);
    }
    int odd = got < 0 ? NONE : differs(file, bytes, at, at + got);
    if (odd != NONE) {
        wrong("byte %d is %02x and not %02x", odd, bytes[odd - at], file->data[odd]);
    }
    if (size_open(opened[slot].fd) != file->size) {
        wrong("it has %d bytes", size_open(opened[slot].fd));
    }
}

static void sync_one(int slot)
{
    struct file *file = &model->files[opened[slot].file];
    doing("sync file %d", opened[slot].file);
    if (fs->fsync_p(0, opened[slot].fd) == 0) {
        file->written = NOWHERE;
        file->synced = file->size;
    } else if (!may_fail()) {
        wrong("%s", strerror(errno));
    }
}

static void resize_to(int slot, int end)
{
    int which = opened[slot].file;
    struct file *file = &model->files[which];
    int was = file->size, wanted = end;
    end = length_of(which, end);
    end = wanted <= was && end > was ? was : end;
    doing("make file %d end at %d, not %d", which, end, was);
    int least = end < was ? end : was, most = end < was ? was : end;
    widen(&file->written, least, 1 << 30);
    file->synced = least < file->synced ? least : file->synced;
    if (fs->dir->ftruncate_p(0, opened[slot].fd, end)) {
        if (!may_fail()) {
            wrong("%s", strerror(errno));
        }
        resized(file, opened[slot].fd, least, most);
        widen(&file->unknown, least, most);
        return;
    }
    if (end > was) {
        memset(file->data + was, 0, end - was);
    }
    file->size = end;
}

static void resize_one(int slot)
{
    int size = model->files[opened[slot].file].size;
    resize_to(slot, by_chance(3) ? rand() % (LARGEST / 3) : rand() % (size + 1));
}

// A file that is there grows by a megabyte, which is more than one change to the tables. The card
// refuses some of those, takes the next, and the power goes. The file must not lead to clusters
// then that the tables have as free.
static void grow_and_be_cut(int slot)
{
    int size = 1 << 20;
    pause_faults(true);
    resize_to(slot, size);
    sync_one(slot);
    pause_faults(false);
    if (model->files[opened[slot].file].size == size) {
        journal_works = rand() % 3;
        journal_fails = 1 + rand() % 3;
        cut_then = rand() % 80;
        double before = fails;
        fails = 1e-12; // nothing else does, or it would not come so far
        write_at(slot, size, 1 + rand() % 5000);
        fails = before;
        journal_works = -1;
    }
}

// A file grows, the card refuses what goes into its folder, and the file is closed. Whoever
// opens it after that has written nothing. If a sync says all the same that all is written it
// has to be: the power goes then.
static void sync_and_be_cut(int slot, int name)
{
    pause_faults(true);
    sync_one(slot);
    pause_faults(false);
    double before = fails;
    fails = 1e-12;
    journal_works = 0;
    journal_fails = 1000;
    cut_then = -1;
    int which = opened[slot].file;
    write_at(slot, model->files[which].size, 1 + rand() % 5000);
    close_one(slot);
    journal_works = -1;
    doing("open %s again", names[name]);
    opened[slot].fd = fs->open_p(0, names[name], O_RDWR, 0);
    if (opened[slot].fd < 0) {
        wrong("%s", strerror(errno));
    }
    model->files[which].open++;
    sync_one(slot);
    fails = before;
    cut_after = 0;
}

// A name that something was taken from can go on as an empty file, if the card fails.
static void nothing_left_at(int name)
{
    bool fails_at_times = fails > 0;
    pause_faults(true);
    int size = size_on_card(names[name]);
    if (size > 0) {
        wrong("it was done, and %s still has %d bytes", names[name], size);
    }
    model->file[name] = size == 0 ? new_file() : NONE;
    model->loose[name] = fails_at_times;
    pause_faults(false);
}

static void rename_one(int from, int to)
{
    int file = model->file[from], had = model->file[to];
    doing("rename %s, file %d, to %s, file %d", names[from], file, names[to], had);
    model->from = from;
    model->to = to;
    model->to_be = file;
    model->had = had;
    model->doing = RENAMING;
    int failed = fs->dir->rename_p(0, names[from], names[to]);
    if (file == NONE) {
        if (!failed || (errno != ENOENT && !may_fail())) {
            wrong("there was nothing to rename: %d", errno);
        }
    } else if (!failed) {
        model->file[to] = file;
        model->file[from] = NONE;
        let_go(had);
        all_written();
        nothing_left_at(from);
    } else if (!may_fail()) {
        wrong("%s", strerror(errno));
    } else {
        pause_faults(true);
        model->loose[to] |= had == NONE;
        model->loose[from] = true;
        if (has(from, file) && has(to, had)) {
            model->loose[from] = false; // nothing has changed
        } else if (has(from, file) && had == NONE && is_empty(to)) {
            model->file[to] = new_file();
        } else if (has(from, NONE) && has(to, file)) {
            model->file[to] = file;
            model->file[from] = NONE;
            let_go(had);
        } else {
            wrong("it failed, and one of the two has what it should not");
        }
        pause_faults(false);
    }
    model->doing = NOTHING;
}

static void delete_one(int name)
{
    int file = model->file[name];
    doing("delete %s, file %d", names[name], file);
    model->from = name;
    model->to_be = file;
    model->doing = DELETING;
    int failed = fs->dir->unlink_p(0, names[name]);
    if (file == NONE) {
        if (!failed || (errno != ENOENT && !may_fail())) {
            wrong("there was nothing to delete: %d", errno);
        }
    } else if (!failed) {
        model->file[name] = NONE;
        let_go(file);
        all_written();
        nothing_left_at(name);
    } else if (!may_fail()) {
        wrong("%s", strerror(errno));
    } else {
        pause_faults(true);
        if (has(name, file)) {
            // Nothing has changed.
        } else if (has(name, NONE) || is_empty(name)) {
            int before = model->maybe[name];
            model->file[name] = has(name, NONE) ? NONE : new_file();
            model->maybe[name] = file;
            model->loose[name] = true;
            let_go(before);
        } else {
            wrong("it failed, and has what it should not");
        }
        pause_faults(false);
    }
    model->doing = NOTHING;
}

// Makes a folder of its own that grows from one cluster to several, and takes it away again:
// the only thing that has FatFs clear room for names that had something else in it.
#define CROWD "/crowd"

static int clear_crowd(void)
{
    char path[300];
    struct dirent *entry;
    struct vdir *folder = fs->dir->opendir_p(0, CROWD);
    int count = 0;
    while (folder && (entry = fs->dir->readdir_p(0, folder))) {
        snprintf(path, sizeof path, CROWD "/%s", entry->d_name);
        if (strncmp(entry->d_name, "one of a crowd, number ", 23) != 0) {
            wrong("nobody has made %s", path);
        }
        count++;
        if (fs->dir->unlink_p(0, path) && fails == 0) {
            wrong("%s: %s", path, strerror(errno));
        }
    }
    if (folder) {
        fs->dir->closedir_p(0, folder);
        if (fs->dir->rmdir_p(0, CROWD) && fails == 0) {
            wrong("the folder is not empty: %s", strerror(errno));
        }
    }
    return count;
}

static void a_crowd(void)
{
    char path[60];
    int made = 0, count = rand() % 40;
    doing("a folder with %d files", count);
    if (fs->dir->mkdir_p(0, CROWD, 0700) && !may_fail()) {
        wrong("%s", strerror(errno));
    }
    for (int n = 0; n < count; n++) {
        snprintf(path, sizeof path, CROWD "/one of a crowd, number %d", n);
        int fd = fs->open_p(0, path, O_RDWR | O_CREAT | O_EXCL, 0);
        if (fd < 0 && errno != ENOENT && !may_fail()) {
            wrong("%s", strerror(errno));
        }
        made += fd >= 0;
        if (fd >= 0) {
            fs->close_p(0, fd);
        }
    }
    bool looks = by_chance(2);
    if (!looks) {
        clear_crowd(); // which can fail
    }
    pause_faults(true);
    int found = clear_crowd();
    if (looks && (found < made || found > count)) {
        wrong("%d files are there, and %d were made", found, made);
    }
    pause_faults(false);
}

// One of the things that somebody does, by chance.
static void step(int most)
{
    int what = rand() % most, slot = rand() % 8, name = rand() % NAMES;
    bool is_open = opened[slot].fd != NONE, writes = is_open && opened[slot].writes;
    if (what < 18 && !is_open) {
        open_one(slot, name);
    } else if (what >= 18 && what < 28 && is_open) {
        close_one(slot);
    } else if (what >= 28 && what < 60 && writes) {
        write_one(slot);
    } else if (what >= 60 && what < 72 && is_open) {
        read_some(slot);
    } else if (what >= 72 && what < 82 && is_open) {
        sync_one(slot);
    } else if (what >= 82 && what < 87 && writes) {
        resize_one(slot);
    } else if (what >= 87 && what < 94) {
        rename_one(name, (name + 1 + rand() % (NAMES - 1)) % NAMES);
    } else if (what >= 94 && what < 99) {
        delete_one(name);
    } else if (what == 99) {
        a_crowd();
    }
}

// The card takes everything but the journal, while a file that has most of the card is emptied
// and others grow. All of them can be read all the same, and at the first try.
static void no_journal(void)
{
    pause_faults(true);
    int rest = fs->open_p(0, "/rest", O_RDWR, 0);
    if (rest < 0) {
        wrong("%s", strerror(errno));
    }
    journal_works = rand() % 5;
    journal_fails = 1 << 30;
    cut_then = -1;
    fails = 1e-12; // nothing else does
    doing("empty a very large file without a journal");
    if (fs->dir->ftruncate_p(0, rest, 0) && errno != EIO) {
        wrong("%s", strerror(errno));
    }
    fs->close_p(0, rest);
    for (int slot = 0; slot < 8; slot++) {
        if (opened[slot].fd != NONE && opened[slot].writes) {
            write_at(slot, model->files[opened[slot].file].size, 1 + rand() % 5000);
            doing("read without a journal");
            for (int name = 0; name < NAMES; name++) {
                if (!has(name, model->file[name])) {
                    wrong("%s is not file %d as it should be", names[name], model->file[name]);
                }
            }
        }
    }
    journal_works = -1;
    pause_faults(false);
    catch_up();
}

// From some write on the card takes no more, and people go on for a while. Whoever has written
// something is told so. All that there is can be read, whatever was being done just then.
static void only_reads(void)
{
    pause_faults(true);
    refuse_after = rand() % 60;
    bool empties = number % TURNS >= TURNS - 4 && by_chance(2);
    int rest = empties ? fs->open_p(0, "/rest", O_RDWR, 0) : NONE;
    if (rest >= 0) {
        // It has most of the card. FatFs is to stop where it can still read all the others.
        doing("empty a very large file");
        if (fs->dir->ftruncate_p(0, rest, 0) && errno != EIO) {
            wrong("%s", strerror(errno));
        }
        fs->close_p(0, rest);
    }
    for (int more = rand() % 60; more > 0; more--) {
        step(99);
    }
    refuse_after = -1;
    refuses = true;
    for (int slot = 0; slot < 8; slot++) {
        if (opened[slot].fd != NONE) {
            sync_one(slot);
        }
    }
    doing("read while the card takes no writes");
    for (int slot = 0; slot < 8; slot++) {
        const struct file *file = &model->files[opened[slot].file];
        if (opened[slot].fd == NONE) {
            continue;
        }
        ssize_t got = fs->pread_p(0, opened[slot].fd, bytes, file->size, 0);
        int odd = got < 0 ? NONE : differs(file, bytes, 0, got);
        if (odd != NONE || got != file->size) {
            wrong("file %d is not what it should be at %d, or ends at %zd and not at %d",
                  opened[slot].file, odd, got, file->size);
        }
    }
    for (int name = 0; name < NAMES; name++) {
        if (!has(name, model->file[name])) {
            wrong("%s is not file %d as it should be", names[name], model->file[name]);
        }
    }
    refuses = false;
    pause_faults(false);
    catch_up();
}

static void start(void)
{
    if (solarpds_volume_start() != ESP_OK || solarpds_files_start("/card") != ESP_OK) {
        wrong("the card does not start");
    }
}

// One turn: the chip starts, and goes on until its work is done or the power goes.
static void work(void)
{
    srand(number);
    doing("start");
    start();
    if (number % TURNS == 0) {
        if (fs->dir->mkdir_p(0, "/d1", 0700) || fs->dir->mkdir_p(0, "/d2", 0700)) {
            wrong("%s", strerror(errno));
        }
        // Every other card is nearly full, so that all that is given up is soon used again.
        int fd = fs->open_p(0, "/rest", O_RDWR | O_CREAT, 0);
        if (number / TURNS % 2
            && fs->dir->ftruncate_p(0, fd, (int)(sectors / 2048 - 4 - rand() % 8) << 20)) {
            wrong("%s", strerror(errno));
        }
        fs->close_p(0, fd);
    }
    for (int slot = 0; slot < 8; slot++) {
        opened[slot].fd = NONE;
    }
    static const double often[] = {0.002, 0.01, 0.03};
    fails = number % 2 ? often[rand() % 3] : 0;
    if (number % 2 && by_chance(3)) {
        most_in_a_row = 60;
        fails /= 10;
    } else if (number % 2 && by_chance(2)) {
        refused = (1 + rand() % 9) / 10.0;
        fails = 1e-9;
    }
    if (number % 4 >= 2) {
        left = rand() % 3;
        model->spoils = left != LEFT_AS_IT_WAS;
        cut_after = rand() % 6000;
    }
    for (int done = 0; done < STEPS; done++) {
        if (fails > 0 && by_chance(8)) {
            catch_up();
        }
        step(100);
        int slot = rand() % 8, name = opened[slot].fd != NONE ? name_of(opened[slot].file) : NONE;
        if (number % 4 == 3 && name != NONE && strstr(names[name], ".db") && opened[slot].writes
            && by_chance(3)) {
            grow_and_be_cut(slot);
        } else if (number % 4 == 3 && name != NONE && opened[slot].writes && by_chance(300)) {
            sync_and_be_cut(slot, name);
        }
    }
    if (number % TURNS >= TURNS - 4 && by_chance(4)) {
        no_journal();
    }
    if (by_chance(2)) {
        only_reads();
    }
    doing("the end");
    pause_faults(true);
    for (int slot = 0; slot < 8; slot++) {
        if (opened[slot].fd != NONE) {
            sync_one(slot);
            close_one(slot);
        }
    }
    for (int name = 0; name < NAMES; name++) {
        if (!has(name, model->file[name])) {
            wrong("%s is not file %d as it should be", names[name], model->file[name]);
        }
    }
}

// What a name has now is what its file has from here on.
static void settle(int name, int file)
{
    model->file[name] = file;
    if (file != NONE) {
        struct file *its = &model->files[file];
        its->used = true;
        its->size = its->synced = read_all(names[name]);
        memcpy(its->data, bytes, its->size);
        its->written = its->unknown = NOWHERE;
    }
}

// The power goes again at the next start, or the card fails, or both.
static void start_and_go(void)
{
    left = 1 + rand() % 2;
    cut_after = rand() % 20;
    fails = by_chance(2) ? 0.1 : 0;
    (void)(solarpds_volume_start() == ESP_OK && solarpds_files_start("/card") == ESP_OK);
}

// Whether a name can have this file after a cut, given what else it may have. If so the file is
// `found`, or another that took its place.
static bool can_have(int name, int file, int *found)
{
    int other = model->maybe[name], size = size_on_card(names[name]);
    if (still_has(name, file)) {
        *found = file;
    } else if (other != NONE && still_has(name, other)) {
        *found = other;
    } else if (model->loose[name] && size == 0 && file == NONE) {
        *found = new_file();
    } else if (model->loose[name] && size == NONE && file != NONE
               && model->files[file].synced == 0) {
        *found = NONE;
    } else {
        return false;
    }
    return true;
}

// A start with a card that takes no writes. What there is can be read all the same. What that
// has to be is for `look` to say, unless all was synced and nothing had failed.
static void start_to_read(void)
{
    doing("start with a card that takes no writes");
    refuses = true;
    start();
    for (int name = 0; name < NAMES; name++) {
        if (!model->all_synced) {
            read_all(names[name]);
        } else if (!has(name, model->file[name])) {
            wrong("%s is not file %d as it should be", names[name], model->file[name]);
        }
    }
    int fd = fs->open_p(0, "/new", O_RDWR | O_CREAT, 0);
    if (fd >= 0 || errno != EIO) {
        wrong("a file was made");
    }
}

// The next start: is all there?
static void look(void)
{
    char before[sizeof model->what];
    strcpy(before, model->what);
    doing("%.170s`, and then `start again", before);
    start();
    clear_crowd();
    int from = model->from, to = model->to, file = model->to_be, one, other;
    bool renames = model->doing == RENAMING && file != NONE;
    for (int name = 0; name < NAMES; name++) {
        int which = model->file[name];
        if (renames && (name == from || name == to)) {
            continue;
        }
        if (can_have(name, which, &one)) {
            settle(name, one);
        } else if (model->doing == OPENING && name == to && file != NONE && is_empty(name)) {
            settle(name, file);
        } else if (model->doing == DELETING && name == from && has(name, NONE)) {
            settle(name, NONE);
        } else if (model->doing == DELETING && name == from && is_empty(name)) {
            settle(name, new_file());
        } else {
            wrong("%s has %d bytes and is not file %d, of %d", names[name],
                  size_on_card(names[name]), which, which == NONE ? 0 : model->files[which].size);
        }
    }
    if (renames) {
        bool made = model->had == NONE && is_empty(to);
        if (can_have(from, file, &one) && (made || can_have(to, model->had, &other))) {
            settle(from, one);
            settle(to, made ? new_file() : other);
        } else if ((is_empty(from) || has(from, NONE)) && still_has(to, file)) {
            settle(to, file);
            settle(from, is_empty(from) ? new_file() : NONE);
        } else {
            wrong("%s has %d bytes and %s %d", names[from], size_on_card(names[from]), names[to],
                  size_on_card(names[to]));
        }
    }
    model->doing = NOTHING;
    for (int n = 0; n < FILES; n++) {
        model->files[n].open = 0;
    }
    all_written();
    for (int n = 0; n < FILES; n++) {
        let_go(n);
    }
}

// One file more in a folder that has some, and the power goes while it is made.
static int cut_in_folder(long after, int how)
{
    char path[40];
    srand(after);
    start();
    fs->dir->mkdir_p(0, "/taken", 0700);
    for (int n = 0; n < 14; n++) {
        if (n == 13) {
            left = how;
            cut_after = after;
        }
        snprintf(path, sizeof path, "/taken/%d", n);
        fs->close_p(0, fs->open_p(0, path, O_RDWR | O_CREAT, 0));
    }
    return 0;
}

// Whether `fsck.fat` finds something that does harm. Room that is nobody's does not, nor a file
// that has more of it than it is long, nor a second table that is behind the first.
static bool is_whole(const char *image)
{
    static const char *const fine[] = {
        "fsck.fat ", " files, ", "Reclaimed ", "Free cluster summary", "uto-", "Leaving filesystem", "Dirty bit",
        "Automatically", "FATs differ", "Using first FAT", "chain length is >",
        "  Truncating file to", "/",
    };
    char command[600], line[600];
    bool whole = true, at_end = false;
    snprintf(command, sizeof command, "fsck.fat -n '%s'", image);
    FILE *said = popen(command, "r");
    while (said && fgets(line, sizeof line, said)) {
        bool is_fine = strspn(line, "\n ") == strlen(line);
        for (size_t n = 0; n < sizeof fine / sizeof *fine; n++) {
            is_fine |= fine[n][0] == '/' ? line[0] == '/' : strstr(line, fine[n]) != NULL;
        }
        at_end |= strstr(line, " files, ") != NULL;
        if (!is_fine) {
            whole = false;
            printf("card %u, turn %u: fsck.fat: %s", number / TURNS, number % TURNS, line);
        }
    }
    pclose(said);
    return whole && at_end;
}

static uint32_t bits_of(const uint8_t *at)
{
    return at[0] | at[1] << 8 | at[2] << 16 | (uint32_t)at[3] << 24;
}

// Follows the clusters of one file or folder to their end, which `fsck.fat` does only as far as
// a file is long: each has to be a cluster that is taken, and by nobody else. Otherwise the file
// goes on in what is given to another later. Then the same for all that is in a folder.
static bool leads_to_an_end(uint32_t cluster, bool is_folder, uint8_t *taken)
{
    uint32_t tables = disk[14] | disk[15] << 8, files = tables + disk[16] * bits_of(disk + 36);
    uint32_t count = (sectors - files) / disk[13] + 2;
    for (; cluster < 0x0ffffff8; cluster = bits_of(disk + tables * SECTOR + cluster * 4) & 0x0fffffff) {
        if (cluster < 2 || cluster >= count || taken[cluster]
            || !(bits_of(disk + tables * SECTOR + cluster * 4) & 0x0fffffff)) {
            printf("card %u, turn %u: a chain leads to cluster %u, which is %s\n", number / TURNS,
                   number % TURNS, cluster,
                   cluster < 2 || cluster >= count ? "none" : taken[cluster] ? "another's" : "free");
            return false;
        }
        taken[cluster] = 1;
        const uint8_t *entry = disk + (files + (size_t)(cluster - 2) * disk[13]) * SECTOR;
        for (int n = 0; is_folder && n < disk[13] * SECTOR && entry[n]; n += 32) {
            uint32_t first = entry[n + 26] | entry[n + 27] << 8 | entry[n + 20] << 16
                             | (uint32_t)entry[n + 21] << 24;
            if (entry[n] != 0xe5 && entry[n] != '.' && !(entry[n + 11] & 8) && first
                && !leads_to_an_end(first, entry[n + 11] & 16, taken)) {
                return false;
            }
        }
    }
    return true;
}

static bool all_lead_to_an_end(void)
{
    uint8_t *taken = calloc(sectors, 1);
    bool so = leads_to_an_end(bits_of(disk + 44), true, taken);
    free(taken);
    return so;
}

static int in_a_child(void (*does)(void))
{
    int status;
    fflush(stdout);
    pid_t child = fork();
    if (child == 0) {
        does();
        fflush(stdout);
        _exit(0);
    }
    waitpid(child, &status, 0);
    return WIFEXITED(status) ? WEXITSTATUS(status) : -WTERMSIG(status);
}

int main(int count, char **given)
{
    int image = count > 2 ? open(given[1], O_RDWR) : -1;
    if (image < 0) {
        fprintf(stderr, "test_files IMAGE FIRST HOW_MANY\n");
        return 2;
    }
    size_t size = lseek(image, 0, SEEK_END);
    sectors = size / SECTOR;
    disk = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, image, 0);
    model = mmap(NULL, sizeof *model, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    uint8_t *empty = malloc(size);
    if (disk == MAP_FAILED || model == MAP_FAILED || !empty) {
        perror("test_files");
        return 2;
    }
    dead = &model->dead;
    first_file = (disk[14] | disk[15] << 8)
                 + disk[16] * (disk[36] | disk[37] << 8 | disk[38] << 16 | (uint32_t)disk[39] << 24);
    if (count == 5 && !strcmp(given[2], "folder")) {
        return cut_in_folder(atol(given[3]), atoi(given[4]));
    } else if (count == 3 && !strcmp(given[2], "start")) {
        start();
        return 0;
    } else if (count != 4) {
        return 2;
    }
    memcpy(empty, disk, size);
    int cuts = 0, bad = 0, first = atoi(given[2]), cards = atoi(given[3]);
    for (int card = first; card < first + cards; card++) {
        srand(card);
        memcpy(disk, empty, size);
        memset(model->files, 0, sizeof model->files);
        memset(model->file, 0xff, sizeof model->file); // NONE
        memset(model->maybe, 0xff, sizeof model->maybe);
        memset(model->loose, 0, sizeof model->loose);
        model->dead = 0;
        model->doing = NOTHING;
        for (int turn = 0; turn < TURNS; turn++) {
            number = card * TURNS + turn;
            int ended = in_a_child(work);
            cuts += ended == CUT;
            for (int more = ended == CUT ? rand() % 4 : 0; more > 0; more--) {
                cuts += in_a_child(start_and_go) == CUT;
                rand(); // the child had what comes next, and the one after it is to have other
            }
            model->all_synced = ended == 0 && turn % 2 == 0;
            int looked = ended == 0 || ended == CUT ? in_a_child(start_to_read) : 0;
            looked = looked == 0 && (ended == 0 || ended == CUT) ? in_a_child(look) : looked;
            if (ended < 0 || looked < 0) {
                printf("card %d, turn %d: it fell with signal %d\n", card, turn, -ended - looked);
            }
            if ((ended != 0 && ended != CUT) || looked != 0 || !is_whole(given[1])
                || !all_lead_to_an_end()) {
                bad++;
                break;
            }
        }
    }
    printf("%d cards, %d cuts, %d wrong\n", cards, cuts, bad);
    memcpy(disk, empty, size);
    return bad != 0;
}

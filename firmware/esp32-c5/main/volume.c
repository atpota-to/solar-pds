// The card's file system: FatFs over the card's sectors, with a journal between the two.
//
// FAT keeps its tables and folders in place and writes over them. If the power goes while a
// sector of a folder is being written, that sector can be left as noise, and with it all the
// files that were named there; and most changes take several sectors, of which some are then
// there and some are not. SQLite expects both of its own files and does not mind. FAT does.
//
// So what FatFs writes of its tables and folders waits here, in memory, until FatFs says that
// a change is whole. Then it goes to the card twice: first all of it to the journal, with a
// checksum, and then to where it belongs. If the power goes during the first, nothing has
// changed; if it goes during the second, the next start does that again.
//
// Between the two a computer may have had the card, which knows nothing of this. To finish the
// change over what it has written there would ruin that. So the journal also says what each
// sector had in it before, and the change is only finished if every sector has that or what it
// was to have. One may have neither, the one that was being written, if no computer would
// write such a thing to a folder or a table. But a folder can have been deleted there, and a
// file be where it was: see `finish`.
//
// What is in files is not kept here: it goes straight to the card, before the change that
// makes it part of a file. Only if the card fails can a sector of one be here: see `owed`.
//
// The journal is in sectors that FAT32 sets aside at its beginning and has no use for: most
// programs that make one set aside 32, and use the first 13 at most.
//
// This also keeps what was last read of the tables and folders in the outside RAM. FatFs reads
// them from the beginning each time that it looks for a name or for a place in a long file.

#include <string.h>

#include "diskio_impl.h"
#include "esp_check.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_rom_crc.h"
#include "ff.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

#include "solarpds.h"

#define SECTOR 512
#define MARK_AT 15    // says whose the sectors after it are
#define JOURNAL_AT 16 // the head, and after it the sectors that wait
#define ROOM 15
#define PIECES 16 // of a sector, for what it had before: 32 bytes, the size of a file's entry
#define PIECE (SECTOR / PIECES)

static const char MARK[] = "Solar PDS keeps its journal in the 16 sectors after this one";
static const char HEAD[16] = "solarpds change";

struct head {
    char is[16];
    uint32_t volume; // the number that the file system got when it was made
    uint32_t count;
    uint32_t sectors[ROOM];
    // Of what was there: the CRC32, and the last byte of each piece's.
    uint32_t before[ROOM];
    uint8_t pieces[ROOM][PIECES];
    uint32_t unread;   // a bit for each of which that is not known, since it could not be read
    uint32_t info;     // the CRC32 of the sector that says how much is free, or 0 for the same
    uint32_t checksum; // of all before it, and of the sectors that follow the head
};
_Static_assert(sizeof(struct head) <= SECTOR, "the head has one sector");

static const char *TAG = "volume";
static FATFS *volume;
static uint32_t number;
static bool journal; // whether there is one
static uint8_t *there; // one sector, to look at what the card has

// What waits for the change to be whole, each with where it belongs. If the card fails there
// can be more than the journal has room for, so that FatFs need not stop with a sector in its
// hands: it would read no other before that is written. Then each ROOM of them are a change of
// their own, and they are written in the order that FatFs made them in. A sector that changes
// again waits again, unless it is in the last of those changes. Otherwise a file could lead to
// a cluster in the first that is only taken in the second.
//
// With more than ENOUGH of them FatFs is told that it failed, so that it stops. The rest is for
// what it still has in its hands then.
#define ENOUGH (8 * ROOM)
#define MANY (10 * ROOM)
static uint8_t (*wait)[SECTOR];
static uint32_t sectors[MANY]; // 0 for one that nobody needs any more
static uint32_t waiting;
static bool held;
static bool too_large; // what is held is more than the journal has room for
static bool failed; // FatFs got an error, and may have stopped in the middle of something

// What the journal on the card has: nothing, something that nobody may finish any more, or a
// change that is whole and has to be finished before anything else is written.
static enum { EMPTY, STALE, WHOLE } on_card;
static uint8_t (*block)[SECTOR]; // the head and the sectors after it, as they are written
static uint32_t places[ROOM];    // where each of those belongs
static uint32_t whole;           // how many they are, if the change is whole
static uint32_t placed;          // and how many of them are there already

// Sectors of files that somebody was told are written, and that the card has not taken. They
// are read from here. They go to the card after the changes that wait by then, and before
// anything new does. There are never more than
// there are files open: as long as there is one, nothing is written to any file.
static struct owed {
    struct owed *next;
    uint32_t sector;
    uint8_t bytes[SECTOR];
} *owed;

#define SEEN 2048 // sectors of tables and folders in the outside RAM: 1 MB
#define WAYS 16   // each can be in one of so many places
static uint32_t *seen; // which one is at each place, or 0
static uint8_t (*seen_as)[SECTOR];

// Where a sector is remembered, or -1.
static int seen_at(uint32_t sector)
{
    uint32_t first = sector % (SEEN / WAYS) * WAYS;
    for (uint32_t at = first; seen && sector && at < first + WAYS; at++) {
        if (seen[at] == sector) {
            return at;
        }
    }
    return -1;
}

static void remember(const uint8_t *bytes, uint32_t sector)
{
    static uint32_t chance = 1;
    if (seen) {
        // One by chance makes room for it. The oldest would be the next that is asked for, when
        // a folder is read again and again that is larger than all this.
        chance = chance * 1664525 + 1013904223;
        uint32_t at = sector % (SEEN / WAYS) * WAYS + (chance >> 16) % WAYS;
        seen[at] = sector;
        memcpy(seen_as[at], bytes, SECTOR);
    }
}

// Reads one sector of a table or a folder, from the card if it has to.
static esp_err_t read_one(uint8_t *to, uint32_t sector)
{
    int at = seen_at(sector);
    if (at >= 0) {
        memcpy(to, seen_as[at], SECTOR);
        return ESP_OK;
    }
    esp_err_t error = solarpds_card_read(to, sector, 1);
    if (error == ESP_OK) {
        remember(to, sector);
    }
    return error;
}

// All that this writes goes through here, so that nothing is remembered that is no longer so.
static esp_err_t write_card(const uint8_t *from, uint32_t sector, unsigned count)
{
    for (unsigned n = 0; n < count; n++) {
        int at = seen_at(sector + n);
        if (at >= 0) {
            seen[at] = 0;
        }
    }
    return solarpds_card_write(from, sector, count);
}

static uint32_t checksum_of(const struct head *head)
{
    uint32_t sum = esp_rom_crc32_le(0, (const uint8_t *)head, offsetof(struct head, checksum));
    return esp_rom_crc32_le(sum, block[1], head->count * SECTOR);
}

static bool is_all_one(const uint8_t *bytes, size_t size)
{
    return memcmp(bytes, bytes + 1, size - 1) == 0;
}

static uint8_t sum_of(const uint8_t *piece)
{
    return esp_rom_crc32_le(0, piece, PIECE);
}

// Takes out of a change the sectors that a file has by now: a folder that is given up can be
// that before the change is whole.
static void leave_to_file(uint32_t sector, unsigned count)
{
    for (uint32_t n = 0; n < waiting; n++) {
        if (sectors[n] >= sector && sectors[n] - sector < count) {
            sectors[n] = 0;
        }
    }
}

// Finishes the change that is in the journal, if there is one, and empties the journal. Until
// it is in place it is read from here. If a write fails, the next call goes on with the same
// sector, so that never more than that one is spoilt.
static esp_err_t finish_change(void)
{
    if (on_card == WHOLE) {
        for (; placed < whole; placed++) {
            ESP_RETURN_ON_ERROR(write_card(block[1 + placed], places[placed], 1), TAG, "a change");
            remember(block[1 + placed], places[placed]);
        }
    }
    if (on_card != EMPTY) {
        memset(block[0], 0, SECTOR);
        ESP_RETURN_ON_ERROR(write_card(block[0], volume->volbase + JOURNAL_AT, 1), TAG, "the head");
        on_card = EMPTY;
    }
    return ESP_OK;
}

static esp_err_t commit(void);

// The same, and after that comes what is owed. If other changes wait they go before that: the
// card may still have another file where it belongs. They also go if there are so many that
// there is no room for new ones. Until the card takes them nothing else is begun then.
static esp_err_t complete(void)
{
    if (waiting && !held && (owed || waiting >= ENOUGH)) {
        ESP_RETURN_ON_ERROR(commit(), TAG, "what was before that");
    }
    ESP_RETURN_ON_ERROR(finish_change(), TAG, "a change");
    while (owed) {
        struct owed *first = owed;
        leave_to_file(first->sector, 1);
        ESP_RETURN_ON_ERROR(write_card(first->bytes, first->sector, 1), TAG, "what is owed");
        owed = first->next;
        free(first);
    }
    return ESP_OK;
}

// Reads what is needed to finish a change, and tries for a second and more: if something is
// taken for spoilt there that is not, half of the change is lost.
static esp_err_t read_patiently(uint8_t *to, uint32_t sector, unsigned count)
{
    esp_err_t error = solarpds_card_read(to, sector, count);
    for (int n = 0; n < 20 && error != ESP_OK; n++) {
        vTaskDelay(pdMS_TO_TICKS(50));
        error = solarpds_card_read(to, sector, count);
    }
    return error;
}

// Whether this is in one of the tables, and not in a folder.
static bool of_table(uint32_t sector)
{
    return sector - volume->fatbase < volume->fsize * volume->n_fats;
}

static uint32_t table_entry(const uint8_t *at)
{
    uint32_t entry;
    memcpy(&entry, at, sizeof entry);
    return entry & 0x0fffffff;
}

// Whether a computer could have written this piece. In a table there are eight clusters in it,
// each of them one that is on the card or a mark. In a folder it is an entry, by the bits that
// are always 0 in one, or empty. Of pieces of noise one in 4,000 passes for an entry.
static bool makes_sense(const uint8_t *piece, bool table)
{
    if (table) {
        for (int n = 0; n < PIECE; n += 4) {
            uint32_t entry = table_entry(piece + n);
            if (entry >= volume->n_fatent && entry < 0x0ffffff7) {
                return false;
            }
        }
        return true;
    }
    if (piece[0] == 0 && is_all_one(piece, PIECE)) {
        return true;
    }
    if (piece[11] == 0x0f) { // part of a long name
        return !piece[12] && !piece[26] && !piece[27];
    }
    return !(piece[11] & 0xc0) && !(piece[12] & ~0x18) && piece[21] < 0x10; // a file
}

// What is `there` now, where the change's sector `n` belongs: something of ours, what a cut has
// left, or what somebody else has written. `moved` is whether somebody else has given clusters
// to a file or taken them from one.
static enum { OURS, SPOILT, STRANGE } judge(const struct head *head, uint32_t n, bool moved)
{
    const uint8_t *new = block[1 + n];
    if (memcmp(there, new, SECTOR) == 0
        || esp_rom_crc32_le(0, there, SECTOR) == head->before[n]) {
        return OURS;
    }
    int piece = 0;
    bool begun = false; // new up to some place, and from there as it was
    while (memcmp(there + piece * PIECE, new + piece * PIECE, PIECE) == 0) {
        begun |= sum_of(there + piece * PIECE) != head->pieces[n][piece];
        piece++;
    }
    // Flash that has been erased is all 0xff on some cards and all 0 on others. A computer has
    // no zeros either where a folder had names, but it has in a table whose clusters are free.
    bool table = of_table(head->sectors[n]);
    const uint8_t *rest = there + piece * PIECE;
    bool spoilt = is_all_one(rest, SECTOR - piece * PIECE) && !(table && moved && !*rest);
    for (; piece < PIECES; piece++) {
        const uint8_t *here = there + piece * PIECE;
        if (sum_of(here) != head->pieces[n][piece]) {
            begun = false;
            spoilt |= !makes_sense(here, table);
        }
    }
    return begun ? OURS : spoilt ? SPOILT : STRANGE;
}

// Whether a sector is of the first folder, which is always there. Uses `there`.
static bool of_root(uint32_t sector)
{
    uint32_t cluster = volume->dirbase, its = (sector - volume->database) / volume->csize + 2;
    // A folder has 65,536 entries at most, and a cluster has room for 16 at least.
    for (int n = 0; n < 4096 && cluster >= 2 && cluster < volume->n_fatent; n++) {
        if (cluster == its) {
            return true;
        }
        if (read_patiently(there, volume->fatbase + cluster / (SECTOR / 4), 1) != ESP_OK) {
            return false;
        }
        cluster = table_entry(there + cluster % (SECTOR / 4) * 4);
    }
    return false;
}

static void give_up(void)
{
    printf("the card: a change that was cut off is given up, since the card has been written to "
           "elsewhere. Have a computer check its file system\n");
    on_card = STALE;
    complete();
}

// Whether the sector in `there` says how much is free, by what is always in one.
static bool is_info(void)
{
    static const uint8_t end[] = {0, 0, 0x55, 0xaa};
    return memcmp(there, "RRaA", 4) == 0 && memcmp(there + 484, "rrAa", 4) == 0
           && memcmp(there + 508, end, sizeof end) == 0;
}

// Whether somebody else has given clusters to a file or taken them from one since the journal
// was written, as far as is known: what the card says of how much is free is something else.
static bool has_moved(const struct head *head)
{
    if (!head->info || read_patiently(there, volume->volbase + 1, 1) != ESP_OK || !is_info()
        || esp_rom_crc32_le(0, there, SECTOR) == head->info) {
        return false;
    }
    for (uint32_t n = 0; n < head->count; n++) {
        if (head->sectors[n] == volume->volbase + 1) {
            return memcmp(there, block[1 + n], SECTOR) != 0;
        }
    }
    return true;
}

// Finishes the change that a cut has left in the journal, if nobody else has written where it
// belongs. If the card takes no writes, what was to be there is read from here.
//
// If somebody else has given clusters away, a folder may be gone, and what looks spoilt be a
// part of a file, unless it is in the first folder or a table. The clusters that the change has
// for a file can also be another's by now, if a program has put the file system in order. So a
// change of which nothing was in place yet is then given up, which harms nothing. One that was
// in place in part is finished: to leave it like that can lose a file that was being renamed.
static void finish(void)
{
    const struct head *head = (const struct head *)block[0];
    int spoilt = -1; // the sector that was being written
    int unread = -1; // one that cannot be read, which may be the same
    bool moved = has_moved(head), begun = false;
    for (uint32_t n = 0; n < head->count; n++) {
        uint32_t sector = head->sectors[n];
        if (read_patiently(there, sector, 1) != ESP_OK) {
            unread = n;
            continue;
        }
        int found = OURS;
        if (sector == volume->volbase + 1) {
            found = is_info() ? OURS : SPOILT;
        } else if (!(head->unread >> n & 1)) {
            found = judge(head, n, moved);
        }
        if (found == STRANGE || (found == SPOILT && spoilt >= 0)
            || (found == SPOILT && moved && !of_table(sector) && !of_root(sector))) {
            give_up();
            return;
        }
        spoilt = found == SPOILT ? (int)n : spoilt;
        begun |= found == SPOILT || memcmp(there, block[1 + n], SECTOR) == 0;
    }
    if (moved && !begun) {
        give_up();
        return;
    }
    int odd = spoilt >= 0 ? spoilt : unread;
    printf("the card: a change that was cut off is finished, of %lu sectors\n", head->count);
    memcpy(places, head->sectors, sizeof places);
    whole = head->count;
    if (odd > 0) {
        // It goes first: if the power goes now as well, there is still only one.
        memcpy(there, block[1], SECTOR);
        memcpy(block[1], block[1 + odd], SECTOR);
        memcpy(block[1 + odd], there, SECTOR);
        places[0] = head->sectors[odd];
        places[odd] = head->sectors[0];
    }
    placed = 0;
    on_card = WHOLE;
    if (complete() != ESP_OK) {
        printf("the card: that cannot be written yet\n");
    }
}

// Has the first change of those that wait written. It is there as soon as the journal is: what
// comes after that can be done again, by the next to write or at the next start.
static esp_err_t write_first(uint32_t size)
{
    struct head *head = (struct head *)block[0];
    uint32_t count = 0;
    for (uint32_t n = 0; n < size; n++) {
        if (sectors[n]) {
            places[count++] = sectors[n];
            memcpy(block[count], wait[n], SECTOR);
        }
    }
    if (!count) {
        return ESP_OK;
    }
    memset(block[0], 0, SECTOR);
    memcpy(head->is, HEAD, sizeof HEAD);
    head->volume = number;
    head->count = count;
    memcpy(head->sectors, places, count * sizeof *places);
    for (uint32_t n = 0; n < count; n++) {
        if (read_one(there, places[n]) != ESP_OK) {
            head->unread |= 1u << n;
            continue;
        }
        head->before[n] = esp_rom_crc32_le(0, there, SECTOR);
        for (int piece = 0; piece < PIECES; piece++) {
            head->pieces[n][piece] = sum_of(there + piece * PIECE);
        }
    }
    if (read_one(there, volume->volbase + 1) == ESP_OK) {
        head->info = esp_rom_crc32_le(0, there, SECTOR);
    }
    head->checksum = checksum_of(head);
    // If this fails they go on waiting, and are written with what comes next. But the journal
    // may be there all the same, and has to go before anything is written that it knows not of.
    on_card = STALE;
    ESP_RETURN_ON_ERROR(write_card(block[0], volume->volbase + JOURNAL_AT, 1 + count), TAG,
                        "the journal");
    on_card = WHOLE;
    whole = count;
    placed = 0;
    return ESP_OK;
}

// Has all that waits written, a change at a time.
static esp_err_t commit(void)
{
    while (waiting) {
        ESP_RETURN_ON_ERROR(finish_change(), TAG, "the change before this one");
        uint32_t size = waiting < ROOM ? waiting : ROOM;
        ESP_RETURN_ON_ERROR(write_first(size), TAG, "a change");
        waiting -= size;
        memmove(sectors, sectors + size, waiting * sizeof *sectors);
        memmove(wait, wait + size, waiting * SECTOR);
        if (!waiting) {
            finish_change(); // which can as well be done later
            return ESP_OK;
        }
    }
    return finish_change();
}

// Where in this list a sector is for the last time, or -1.
static int in(const uint32_t *list, uint32_t count, uint32_t sector)
{
    int at = count - 1;
    while (at >= 0 && list[at] != sector) {
        at--;
    }
    return at;
}

static DRESULT told(esp_err_t error)
{
    failed |= error != ESP_OK;
    return error == ESP_OK ? RES_OK : RES_ERROR;
}

// Reads what is in files: from the card, but for what it is owed.
static esp_err_t read_data(uint8_t *to, uint32_t sector, unsigned count)
{
    const struct owed *here = owed;
    while (here && (here->sector < sector || here->sector - sector >= count)) {
        here = here->next;
    }
    if (!here) {
        return count ? solarpds_card_read(to, sector, count) : ESP_OK;
    }
    unsigned before = here->sector - sector;
    ESP_RETURN_ON_ERROR(read_data(to, sector, before), TAG, "before what is owed");
    memcpy(to + before * SECTOR, here->bytes, SECTOR);
    return read_data(to + (before + 1) * SECTOR, here->sector + 1, count - before - 1);
}

// FatFs has its tables and folders in `win`, one sector at a time, and nothing else.
static DRESULT volume_read(BYTE drive, BYTE *to, uint32_t sector, UINT count)
{
    if (to != volume->win || count != 1) {
        return told(read_data(to, sector, count));
    }
    int at = in(sectors, waiting, sector);
    if (at >= 0) {
        memcpy(to, wait[at], SECTOR);
        return RES_OK;
    }
    at = on_card == WHOLE ? in(places, whole, sector) : -1;
    if (at >= 0) {
        memcpy(to, block[1 + at], SECTOR);
        return RES_OK;
    }
    return told(read_one(to, sector));
}

// Takes a sector of a table or a folder, which waits until the change is whole.
static esp_err_t wait_with(const uint8_t *from, uint32_t sector)
{
    int at = in(sectors, waiting, sector), last = waiting ? (waiting - 1) / ROOM * ROOM : 0;
    bool more = at < last;
    if (more) {
        if (waiting && (waiting % ROOM == 0 || waiting >= ENOUGH)) {
            // A change that is larger than the journal goes in parts, unless it may not.
            too_large = held;
            if (held) {
                return ESP_ERR_NO_MEM;
            }
            // Until that is done nothing is written to files: see `write_data`.
            failed |= commit() != ESP_OK;
            if (waiting == MANY) {
                return ESP_ERR_NO_MEM;
            }
        }
        at = waiting++;
        sectors[at] = sector;
    }
    memcpy(wait[at], from, SECTOR);
    return more && at >= ENOUGH ? ESP_ERR_NO_MEM : ESP_OK;
}

static esp_err_t write_data(const uint8_t *from, uint32_t sector, unsigned count)
{
    if (failed && !held) {
        // FatFs may take a file for deleted, and its clusters for free, that the card still has
        // under its name. That has to be so there as well before others have them.
        ESP_RETURN_ON_ERROR(commit(), TAG, "what failed before");
        failed = false;
    }
    ESP_RETURN_ON_ERROR(complete(), TAG, "the change before this one");
    leave_to_file(sector, count);
    return write_card(from, sector, count);
}

static DRESULT volume_write(BYTE drive, const BYTE *from, uint32_t sector, UINT count)
{
    bool waits = journal && from == volume->win && count == 1;
    return told(waits ? wait_with(from, sector) : write_data(from, sector, count));
}

static DSTATUS volume_status(BYTE drive)
{
    return 0;
}

static DRESULT volume_ioctl(BYTE drive, BYTE what, void *out)
{
    switch (what) {
    case CTRL_SYNC:
        // A write returns when the card says it is done with it, so there is no more to wait for.
        // If no change waits, the last one is in the journal at least.
        return held || !waiting ? RES_OK : told(commit());
    case GET_SECTOR_COUNT:
        *(LBA_t *)out = solarpds_card_sectors();
        return RES_OK;
    case GET_SECTOR_SIZE:
        *(WORD *)out = SECTOR;
        return RES_OK;
    default:
        return RES_PARERR;
    }
}

// Has FatFs read again what it goes by, and count nothing: the free clusters that a card says
// it has are wrong after a cut in the middle of a large change, and FatFs refuses to write as
// soon as that count is at its end. Without one it looks. The card is told as well.
static void look_again(void)
{
    volume->wflag = 0;
    volume->winsect = (LBA_t)-1;
    if (volume->free_clst != 0xffffffff) {
        volume->free_clst = 0xffffffff;
        volume->fsi_flag |= 1;
    }
}

esp_err_t solarpds_volume_ready(void)
{
    return complete();
}

bool solarpds_volume_owe(const uint8_t *bytes, uint32_t sector)
{
    struct owed *new = heap_caps_malloc(sizeof *new, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    if (!new) {
        return false;
    }
    new->sector = sector;
    memcpy(new->bytes, bytes, SECTOR);
    new->next = owed;
    owed = new;
    return true;
}

bool solarpds_volume_owes(void)
{
    return owed;
}

esp_err_t solarpds_volume_hold(void)
{
    // What was changed before goes first, so that it is neither split by this change nor lost
    // with it. FatFs may have a sector of that in its hands, and gives it up as it does itself.
    uint32_t sector = volume->winsect;
    if (volume->wflag) {
        bool of_first = sector - volume->fatbase < volume->fsize;
        if (volume_write(0, volume->win, sector, 1) != RES_OK
            || (of_first && volume->n_fats == 2
                && volume_write(0, volume->win, sector + volume->fsize, 1) != RES_OK)) {
            return ESP_FAIL;
        }
        volume->wflag = 0;
    }
    ESP_RETURN_ON_ERROR(commit(), TAG, "what was before a change");
    ESP_RETURN_ON_ERROR(complete(), TAG, "what was before a change");
    held = true;
    return ESP_OK;
}

esp_err_t solarpds_volume_release(void)
{
    held = false;
    return commit();
}

bool solarpds_volume_undoes(void)
{
    return journal;
}

bool solarpds_volume_undo(void)
{
    bool was = too_large;
    held = too_large = false;
    if (journal) {
        waiting = 0;
        failed = false;
        look_again();
    }
    return was;
}

// Finds the journal or makes one, and finishes the change that is in it. A card that takes no
// writes can still be read.
static esp_err_t start_journal(void)
{
    uint32_t base = volume->volbase;
    if (volume->fs_type != FS_FAT32 || volume->fatbase - base < JOURNAL_AT + 1 + ROOM) {
        ESP_LOGW(TAG, "this file system has no room for a journal, so a cut in the power can harm it");
        return ESP_OK;
    }
    block = heap_caps_malloc((2 + ROOM) * SECTOR, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    wait = heap_caps_malloc(MANY * SECTOR, MALLOC_CAP_SPIRAM);
    ESP_RETURN_ON_FALSE(block && wait, ESP_ERR_NO_MEM, TAG, "no memory");
    there = block[1 + ROOM];
    ESP_RETURN_ON_ERROR(solarpds_card_read(block[0], base, 1), TAG, "the first sector");
    memcpy(&number, block[0] + 67, sizeof number); // BS_VolID32

    ESP_RETURN_ON_ERROR(solarpds_card_read(block[0], base + MARK_AT, 1), TAG, "the mark");
    if (memcmp(block[0], MARK, sizeof MARK) != 0) {
        if (solarpds_card_read(block[0], base + JOURNAL_AT, 1 + ROOM) != ESP_OK || block[0][0]
            || !is_all_one(block[0], (1 + ROOM) * SECTOR)) {
            ESP_LOGW(TAG, "somebody has something where the journal would be, so there is none, "
                          "and a cut in the power can harm the file system");
            return ESP_OK;
        }
        memcpy(block[0], MARK, sizeof MARK);
        if (solarpds_card_write(block[0], base + MARK_AT, 1) != ESP_OK) {
            ESP_LOGW(TAG, "there is no journal, since the card takes no writes");
            return ESP_OK;
        }
        memset(block[0], 0, SECTOR);
    } else {
        // Only what there is of it: the rest can have been spoilt before, and nobody misses it.
        const struct head *head = (const struct head *)block[0];
        esp_err_t error = read_patiently(block[0], base + JOURNAL_AT, 1);
        bool is_one = error == ESP_OK && memcmp(head->is, HEAD, sizeof HEAD) == 0
                      && head->volume == number && head->count && head->count <= ROOM;
        if (is_one) {
            error = read_patiently(block[1], base + JOURNAL_AT + 1, head->count);
        }
        if (error != ESP_OK) {
            // The power went while it was being written, so nothing has changed anywhere else.
            // Once it has been written again it can be read again.
            printf("the card: the journal cannot be read, and is begun anew\n");
            on_card = STALE;
        } else if (is_one && head->checksum == checksum_of(head)) {
            finish();
        }
    }
    journal = true;
    return ESP_OK;
}

esp_err_t solarpds_volume_start(void)
{
    static const ff_diskio_impl_t sectors_of = {
        .init = volume_status,
        .status = volume_status,
        .read = volume_read,
        .write = volume_write,
        .ioctl = volume_ioctl,
    };
    ff_diskio_register(0, &sectors_of);
    // FatFs has a sector in this, so it is where the card's hardware can reach. A card that
    // it cannot read is left as it is: it could be somebody's.
    volume = heap_caps_calloc(1, sizeof *volume, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    ESP_RETURN_ON_FALSE(volume, ESP_ERR_NO_MEM, TAG, "no memory");
    FRESULT res = f_mount(volume, "0:", 1);
    ESP_RETURN_ON_FALSE(res == FR_OK, ESP_FAIL, TAG, "there is no FAT on it: %d", res);
    ESP_RETURN_ON_ERROR(start_journal(), TAG, "the journal");
    look_again();
    seen = heap_caps_calloc(SEEN, sizeof *seen, MALLOC_CAP_SPIRAM);
    seen_as = heap_caps_malloc(SEEN * SECTOR, MALLOC_CAP_SPIRAM);
    ESP_RETURN_ON_FALSE(seen && seen_as, ESP_ERR_NO_MEM, TAG, "no memory");
    return ESP_OK;
}

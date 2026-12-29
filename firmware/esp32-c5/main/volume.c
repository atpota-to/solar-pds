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
// write such a thing.
//
// What is in files is not kept here: it goes straight to the card, before the change that
// makes it part of a file.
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
    uint32_t checksum; // of all before it, and of the sectors that follow the head
};
_Static_assert(sizeof(struct head) <= SECTOR, "the head has one sector");

static const char *TAG = "volume";
static FATFS *volume;
static uint32_t number;
static bool journal; // whether there is one
static uint8_t (*block)[SECTOR]; // the head and the sectors that wait, as they are written
static uint8_t *there;           // one sector, to look at what the card has
static uint32_t sectors[ROOM];   // where each of those belongs
static uint32_t waiting;
static uint32_t placed; // how many of them are there already, once the journal is written
static bool held;

// What the journal on the card has: nothing, something that nobody may finish any more, or a
// change that is whole and has to be finished before anything else is written.
static enum { EMPTY, STALE, WHOLE } on_card;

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

// Finishes the change that is in the journal, if there is one, and empties the journal. What
// was not put in place yet goes on waiting, and is read from here. If a write fails, the next
// call goes on with the same sector, so that never more than that one is spoilt.
static esp_err_t complete(void)
{
    if (on_card == WHOLE) {
        for (; placed < waiting; placed++) {
            ESP_RETURN_ON_ERROR(write_card(block[1 + placed], sectors[placed], 1), TAG, "a change");
            remember(block[1 + placed], sectors[placed]);
        }
    }
    if (on_card != EMPTY) {
        memset(block[0], 0, SECTOR);
        ESP_RETURN_ON_ERROR(write_card(block[0], volume->volbase + JOURNAL_AT, 1), TAG, "the head");
        waiting = on_card == WHOLE ? 0 : waiting;
        on_card = EMPTY;
    }
    return ESP_OK;
}

// Whether a computer could have written this piece: it is empty, or an entry of a folder, by
// the bits that are always 0 in one, or eight of a table, which have 28 bits each. Of pieces
// of noise one in 4,000 passes.
static bool makes_sense(const uint8_t *piece)
{
    if (piece[0] == 0 && is_all_one(piece, PIECE)) {
        return true;
    }
    if (piece[11] == 0x0f) { // part of a long name
        return !piece[12] && !piece[26] && !piece[27];
    }
    if (!(piece[11] & 0xc0) && !(piece[12] & ~0x18) && piece[21] < 0x10) { // a file
        return true;
    }
    for (int n = 3; n < PIECE; n += 4) {
        if (piece[n] & 0xf0) {
            return false;
        }
    }
    return true;
}

// What is `there` now, where the change's sector `n` belongs: something of ours, noise, or
// what somebody else has written.
static enum { OURS, SPOILT, STRANGE } judge(const struct head *head, uint32_t n)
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
    bool spoilt = is_all_one(there, SECTOR);
    for (; piece < PIECES; piece++) {
        const uint8_t *here = there + piece * PIECE;
        if (sum_of(here) != head->pieces[n][piece]) {
            begun = false;
            spoilt |= !makes_sense(here);
        }
    }
    return begun ? OURS : spoilt ? SPOILT : STRANGE;
}

// Finishes the change that a cut has left in the journal, if nobody else has written where it
// belongs. If the card takes no writes, what was to be there is read from here.
static void finish(void)
{
    const struct head *head = (const struct head *)block[0];
    int odd = -1; // the sector that was being written
    for (uint32_t n = 0; n < head->count; n++) {
        // Nothing can be said of one that cannot be read, now or when the change was made.
        if (head->unread >> n & 1 || solarpds_card_read(there, head->sectors[n], 1) != ESP_OK) {
            continue;
        }
        int found = judge(head, n);
        if (found == STRANGE || (found == SPOILT && odd >= 0)) {
            printf("the card: a change that was cut off is given up, since the card has been "
                   "written to elsewhere. Have a computer check its file system\n");
            on_card = STALE;
            complete();
            return;
        }
        odd = found == SPOILT ? (int)n : odd;
    }
    printf("the card: a change that was cut off is finished, of %lu sectors\n", head->count);
    memcpy(sectors, head->sectors, sizeof sectors);
    waiting = head->count;
    if (odd > 0) {
        // It goes first: if the power goes now as well, there is still only one.
        memcpy(there, block[1], SECTOR);
        memcpy(block[1], block[1 + odd], SECTOR);
        memcpy(block[1 + odd], there, SECTOR);
        sectors[0] = head->sectors[odd];
        sectors[odd] = head->sectors[0];
    }
    placed = 0;
    on_card = WHOLE;
    if (complete() != ESP_OK) {
        printf("the card: that cannot be written yet\n");
    }
}

// Has what waits written, as one change. It is there as soon as the journal is: what comes
// after that can be done again, by the next to write or at the next start.
static esp_err_t commit(void)
{
    ESP_RETURN_ON_ERROR(complete(), TAG, "the change before this one");
    if (!waiting) {
        return ESP_OK;
    }
    struct head *head = (struct head *)block[0];
    memset(block[0], 0, SECTOR);
    memcpy(head->is, HEAD, sizeof HEAD);
    head->volume = number;
    head->count = waiting;
    memcpy(head->sectors, sectors, sizeof sectors);
    for (uint32_t n = 0; n < waiting; n++) {
        if (read_one(there, sectors[n]) != ESP_OK) {
            head->unread |= 1u << n;
            continue;
        }
        head->before[n] = esp_rom_crc32_le(0, there, SECTOR);
        for (int piece = 0; piece < PIECES; piece++) {
            head->pieces[n][piece] = sum_of(there + piece * PIECE);
        }
    }
    head->checksum = checksum_of(head);
    // If this fails they go on waiting, and are written with what comes next. But the journal
    // may be there all the same, and has to go before anything is written that it knows not of.
    on_card = STALE;
    ESP_RETURN_ON_ERROR(write_card(block[0], volume->volbase + JOURNAL_AT, 1 + waiting), TAG,
                        "the journal");
    on_card = WHOLE;
    placed = 0;
    complete();
    return ESP_OK;
}

static uint8_t *waits(uint32_t sector)
{
    for (uint32_t n = 0; n < waiting; n++) {
        if (sectors[n] == sector) {
            return block[1 + n];
        }
    }
    return NULL;
}

// FatFs has its tables and folders in `win`, one sector at a time, and nothing else.
static DRESULT volume_read(BYTE drive, BYTE *to, uint32_t sector, UINT count)
{
    if (to != volume->win || count != 1) {
        return solarpds_card_read(to, sector, count) == ESP_OK ? RES_OK : RES_ERROR;
    }
    const uint8_t *here = waits(sector);
    if (here) {
        memcpy(to, here, SECTOR);
        return RES_OK;
    }
    return read_one(to, sector) == ESP_OK ? RES_OK : RES_ERROR;
}

static DRESULT volume_write(BYTE drive, const BYTE *from, uint32_t sector, UINT count)
{
    if (complete() != ESP_OK) {
        return RES_ERROR;
    }
    if (journal && from == volume->win && count == 1) {
        uint8_t *here = waits(sector);
        if (!here) {
            // A change that is larger than the journal goes in parts, unless it may not.
            if (waiting == ROOM && (held || commit() != ESP_OK || complete() != ESP_OK)) {
                return RES_ERROR;
            }
            sectors[waiting++] = sector;
            here = block[waiting];
        }
        memcpy(here, from, SECTOR);
        return RES_OK;
    }
    // A folder's sectors that were given up can be a file's before the change is whole.
    for (uint32_t n = 0; n < waiting;) {
        if (sectors[n] >= sector && sectors[n] - sector < count) {
            waiting--;
            sectors[n] = sectors[waiting];
            memcpy(block[1 + n], block[1 + waiting], SECTOR);
        } else {
            n++;
        }
    }
    return write_card(from, sector, count) == ESP_OK ? RES_OK : RES_ERROR;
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
        return held || commit() == ESP_OK ? RES_OK : RES_ERROR;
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

esp_err_t solarpds_volume_hold(void)
{
    // What was changed before goes first, so that it is neither split by this change nor lost
    // with it. FatFs may have a sector of that in its hands, and gives it up as it does itself.
    uint32_t sector = volume->winsect;
    if (volume->wflag) {
        bool of_table = sector - volume->fatbase < volume->fsize;
        if (volume_write(0, volume->win, sector, 1) != RES_OK
            || (of_table && volume->n_fats == 2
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

void solarpds_volume_undo(void)
{
    held = false;
    if (journal && on_card != WHOLE) {
        waiting = 0;
        look_again();
    }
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
    ESP_RETURN_ON_FALSE(block, ESP_ERR_NO_MEM, TAG, "no memory");
    there = block[1 + ROOM];
    ESP_RETURN_ON_ERROR(solarpds_card_read(block[0], base, 1), TAG, "the first sector");
    memcpy(&number, block[0] + 67, sizeof number); // BS_VolID32

    ESP_RETURN_ON_ERROR(solarpds_card_read(block[0], base + MARK_AT, 1), TAG, "the mark");
    bool ours = memcmp(block[0], MARK, sizeof MARK) == 0;
    ESP_RETURN_ON_ERROR(solarpds_card_read(block[0], base + JOURNAL_AT, 1 + ROOM), TAG, "the journal");
    if (!ours) {
        if (block[0][0] || !is_all_one(block[0], (1 + ROOM) * SECTOR)) {
            ESP_LOGW(TAG, "somebody has something where the journal would be, so there is none, and "
                          "a cut in the power can harm the file system");
            return ESP_OK;
        }
        memcpy(block[0], MARK, sizeof MARK);
        if (solarpds_card_write(block[0], base + MARK_AT, 1) != ESP_OK) {
            ESP_LOGW(TAG, "there is no journal, since the card takes no writes");
            return ESP_OK;
        }
    }
    journal = true;
    const struct head *head = (const struct head *)block[0];
    if (memcmp(head->is, HEAD, sizeof HEAD) == 0 && head->volume == number && head->count
        && head->count <= ROOM && head->checksum == checksum_of(head)) {
        finish();
    }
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

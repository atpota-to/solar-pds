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
// What is in files is not kept here: it goes straight to the card, before the change that
// makes it part of a file.
//
// The journal is in sectors that FAT32 sets aside at its beginning and has no use for: most
// programs that make one set aside 32, and use the first 13 at most.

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

static const char MARK[] = "Solar PDS keeps its journal in the 16 sectors after this one";
static const char HEAD[16] = "solarpds change";

struct head {
    char is[16];
    uint32_t volume; // the number that the file system got when it was made
    uint32_t count;
    uint32_t sectors[ROOM];
    uint32_t checksum; // of all before it, and of the sectors that follow the head
};

static const char *TAG = "volume";
static FATFS *volume;
static uint32_t number;
static bool journal; // whether there is one
static uint8_t (*block)[SECTOR]; // the head and the sectors that wait, as they are written
static uint32_t sectors[ROOM];   // where each of those belongs
static uint32_t waiting;
static bool held;

static uint32_t checksum_of(const struct head *head)
{
    uint32_t sum = esp_rom_crc32_le(0, (const uint8_t *)head, offsetof(struct head, checksum));
    return esp_rom_crc32_le(sum, block[1], head->count * SECTOR);
}

// Writes the sectors that wait to where they belong, and then takes the journal's head away,
// so that nothing of this is done again once somebody else has written there.
static esp_err_t put_in_place(void)
{
    const struct head *head = (const struct head *)block[0];
    for (uint32_t n = 0; n < head->count; n++) {
        ESP_RETURN_ON_ERROR(solarpds_card_write(block[1 + n], head->sectors[n], 1), TAG, "a change");
    }
    memset(block[0], 0, SECTOR);
    return solarpds_card_write(block[0], volume->volbase + JOURNAL_AT, 1);
}

static esp_err_t commit(void)
{
    if (!waiting) {
        return ESP_OK;
    }
    struct head *head = (struct head *)block[0];
    memset(block[0], 0, SECTOR);
    memcpy(head->is, HEAD, sizeof HEAD);
    head->volume = number;
    head->count = waiting;
    memcpy(head->sectors, sectors, sizeof sectors);
    head->checksum = checksum_of(head);
    // If any of this fails they go on waiting, and are written with what comes next.
    ESP_RETURN_ON_ERROR(
        solarpds_card_write(block[0], volume->volbase + JOURNAL_AT, 1 + waiting), TAG, "the journal");
    ESP_RETURN_ON_ERROR(put_in_place(), TAG, "putting a change in place");
    waiting = 0;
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
    const uint8_t *here = to == volume->win ? waits(sector) : NULL;
    if (here) {
        memcpy(to, here, SECTOR);
        return RES_OK;
    }
    return solarpds_card_read(to, sector, count) == ESP_OK ? RES_OK : RES_ERROR;
}

static DRESULT volume_write(BYTE drive, const BYTE *from, uint32_t sector, UINT count)
{
    if (journal && from == volume->win && count == 1) {
        uint8_t *here = waits(sector);
        if (!here) {
            // A change that is larger than the journal goes in parts.
            if (waiting == ROOM && commit() != ESP_OK) {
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
    return solarpds_card_write(from, sector, count) == ESP_OK ? RES_OK : RES_ERROR;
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

void solarpds_volume_hold(void)
{
    held = true;
}

esp_err_t solarpds_volume_release(void)
{
    held = false;
    return commit();
}

static bool is_empty(const uint8_t *bytes, size_t size)
{
    return !bytes[0] && memcmp(bytes, bytes + 1, size - 1) == 0;
}

// Finds the journal or makes one, and finishes the change that is in it.
static esp_err_t start_journal(void)
{
    uint32_t base = volume->volbase;
    if (volume->fs_type != FS_FAT32 || volume->fatbase - base < JOURNAL_AT + 1 + ROOM) {
        ESP_LOGW(TAG, "this file system has no room for a journal, so a cut in the power can harm it");
        return ESP_OK;
    }
    block = heap_caps_malloc((1 + ROOM) * SECTOR, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    ESP_RETURN_ON_FALSE(block, ESP_ERR_NO_MEM, TAG, "no memory");
    ESP_RETURN_ON_ERROR(solarpds_card_read(block[0], base, 1), TAG, "the first sector");
    memcpy(&number, block[0] + 67, sizeof number); // BS_VolID32

    ESP_RETURN_ON_ERROR(solarpds_card_read(block[0], base + MARK_AT, 1), TAG, "the mark");
    bool ours = memcmp(block[0], MARK, sizeof MARK) == 0;
    ESP_RETURN_ON_ERROR(solarpds_card_read(block[0], base + JOURNAL_AT, 1 + ROOM), TAG, "the journal");
    if (!ours) {
        if (!is_empty(block[0], (1 + ROOM) * SECTOR)) {
            ESP_LOGW(TAG, "somebody has something where the journal would be, so there is none, and "
                          "a cut in the power can harm the file system");
            return ESP_OK;
        }
        memcpy(block[0], MARK, sizeof MARK);
        ESP_RETURN_ON_ERROR(solarpds_card_write(block[0], base + MARK_AT, 1), TAG, "the mark");
    }
    journal = true;
    const struct head *head = (const struct head *)block[0];
    if (memcmp(head->is, HEAD, sizeof HEAD) == 0 && head->volume == number && head->count
        && head->count <= ROOM && head->checksum == checksum_of(head)) {
        printf("the card: a change that was cut off is finished, of %lu sectors\n", head->count);
        return put_in_place();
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
    // This has read where things are and nothing that the journal could change: the count of
    // free clusters on the card is not believed, by `sdkconfig.defaults`.
    return start_journal();
}

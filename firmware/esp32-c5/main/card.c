// The card: brings it up over SPI, and reads and writes its sectors.
//
// ESP-IDF has all of this ready made. It is done here so that there is one way to the card
// and not two (the second would keep files open behind the back of `files.c`), so that what
// goes to it can be counted, and so that a test can have the power go between two sectors.

#include <string.h>

#include "driver/gpio.h"
#include "driver/sdspi_host.h"
#include "driver/spi_common.h"
#include "esp_check.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_random.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "sdkconfig.h"
#include "sd_protocol_defs.h"
#include "sdmmc_cmd.h"

#include "solarpds.h"

#if CONFIG_SOLARPDS_BOARD_XIAO
// The three pins that the XIAO marks for SPI, and D2 to select the card, as on Seeed's
// Expansion Base.
#define PIN_SCK 8
#define PIN_MISO 9
#define PIN_MOSI 10
#define PIN_CS 25
#else
// The T-Dongle's card is in its USB plug. The pins are from LilyGO's schematic, V1.1, and
// its page says the same.
#define PIN_SCK 6
#define PIN_MISO 7
#define PIN_MOSI 2
#define PIN_CS 23
// Its display is on the first and third of those as well.
#define PIN_DISPLAY_CS 10
#define PIN_DISPLAY_LIGHT 0
#endif

#define SECTOR 512

static const char *TAG = "card";
static sdmmc_card_t *card;
static struct solarpds_card_use use;
static uint32_t cut_after; // sectors still to be written before the power "goes"; 0 for never
static int cut_leaves;     // how the last of them is left: an `enum solarpds_left`
static uint32_t fail_one_in; // for a test: how seldom a transfer fails; 0 for never
static uint32_t fail_times;  // how many fail in a row
static uint32_t failing;     // how many of those are still to come
static uint32_t unread;      // for a test: a sector that cannot be read until it is written, or 0
static int64_t refuse_until; // for a test: until when nothing is written, in us since the start

// Every command to the card goes through here, for two reasons.
//
// If a write of several sectors fails, ESP-IDF asks the card how many of them it has, and if
// the card can say, reports that the write went well (`sdmmc_write_sectors_dma` in version
// 6.1.1). It asks this for no other reason, so an answer is made an error here.
//
// And a test can have commands fail.
static esp_err_t command(int slot, sdmmc_command_t *what)
{
    bool moves = what->opcode == MMC_READ_BLOCK_SINGLE || what->opcode == MMC_READ_BLOCK_MULTIPLE
                 || what->opcode == MMC_WRITE_BLOCK_SINGLE
                 || what->opcode == MMC_WRITE_BLOCK_MULTIPLE;
    if (fail_one_in && moves) {
        if (!failing && esp_random() % fail_one_in == 0) {
            failing = fail_times;
        }
        if (failing) {
            failing--;
            return ESP_ERR_INVALID_CRC;
        }
    }
    esp_err_t error = sdspi_host_do_transaction(slot, what);
    return what->opcode == SD_APP_SEND_NUM_WR_BLOCKS && error == ESP_OK ? ESP_FAIL : error;
}

// Reads or writes, and tries twice more if it fails: one spoiled bit on the wires is enough
// for that. The card may be in the middle of sending, so it is told to stop first.
static esp_err_t transfer(uint8_t *to, const uint8_t *from, uint32_t sector, unsigned count)
{
    esp_err_t error = ESP_FAIL;
    for (int time = 0; time < 3 && error != ESP_OK; time++) {
        if (time) {
            sdmmc_command_t stop = {
                .opcode = MMC_STOP_TRANSMISSION,
                .flags = SCF_CMD_AC | SCF_RSP_R1B,
                .timeout_ms = 1000,
            };
            sdspi_host_do_transaction(card->host.slot, &stop);
            vTaskDelay(pdMS_TO_TICKS(10));
        }
        error = to ? sdmmc_read_sectors(card, to, sector, count)
                   : sdmmc_write_sectors(card, from, sector, count);
    }
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "%s %u sectors at %lu, three times: %s", to ? "reading" : "writing", count,
                 sector, esp_err_to_name(error));
    }
    return error;
}

esp_err_t solarpds_card_read(uint8_t *to, uint32_t sector, unsigned count)
{
    use.reads++;
    use.sectors_read += count;
    if (unread && unread >= sector && unread - sector < count) {
        return ESP_FAIL;
    }
    return transfer(to, NULL, sector, count);
}

// For a test: what the card may hold if the power goes in the middle of a write. The sectors
// before the one it was at are written, and that one is as it was, or is noise, or has its new
// contents up to some entry and noise or erased flash after that. Nothing follows.
static void cut(const uint8_t *from, uint32_t sector, unsigned whole)
{
    static DMA_ATTR uint8_t spoilt[SECTOR];
    if (whole) {
        sdmmc_write_sectors(card, from, sector, whole);
    }
    if (cut_leaves != LEFT_AS_IT_WAS) {
        size_t good = cut_leaves == LEFT_TORN ? 32 * (1 + esp_random() % 15) : 0;
        memcpy(spoilt, from + whole * SECTOR, good);
        uint32_t rest = cut_leaves == LEFT_TORN ? esp_random() % 3 : 0;
        if (rest) {
            // Flash that has been erased is all ones on some cards and all zeros on others.
            memset(spoilt + good, rest == 1 ? 0xff : 0, sizeof spoilt - good);
        } else {
            esp_fill_random(spoilt + good, sizeof spoilt - good);
        }
        sdmmc_write_sectors(card, spoilt, sector + whole, 1);
    }
    printf("CUT: at sector %lu, the %u of a write\n", sector + whole, whole + 1);
    fflush(stdout);
    while (true) {
        vTaskDelay(portMAX_DELAY);
    }
}

esp_err_t solarpds_card_write(const uint8_t *from, uint32_t sector, unsigned count)
{
    if (esp_timer_get_time() < refuse_until) {
        return ESP_FAIL;
    }
    use.writes++;
    use.sectors_written += count;
    if (cut_after) {
        if (cut_after <= count) {
            cut(from, sector, cut_after - 1);
        }
        cut_after -= count;
    }
    esp_err_t error = transfer(NULL, from, sector, count);
    if (error == ESP_OK && unread >= sector && unread - sector < count) {
        unread = 0;
    }
    return error;
}

uint32_t solarpds_card_sectors(void)
{
    return card->csd.capacity;
}

// The display must not take what goes to the card for its own, so it is told that it is not
// meant, and its light is put out: a high level does that, by the schematic.
static void leave_the_display(void)
{
#ifdef PIN_DISPLAY_CS
    const int pins[] = {PIN_DISPLAY_CS, PIN_DISPLAY_LIGHT};
    for (int n = 0; n < 2; n++) {
        gpio_set_level(pins[n], 1);
        gpio_set_direction(pins[n], GPIO_MODE_OUTPUT);
    }
#endif
}

// While the chip sleeps, ESP-IDF lets go of its pins, and the card and the display would take
// what they like from that. These it is to hold.
static void hold_in_sleep(void)
{
    static const int pins[] = {
        PIN_SCK, PIN_MISO, PIN_MOSI, PIN_CS,
#ifdef PIN_DISPLAY_CS
        PIN_DISPLAY_CS, PIN_DISPLAY_LIGHT,
#endif
    };
    for (size_t n = 0; n < sizeof pins / sizeof *pins; n++) {
        gpio_sleep_sel_dis(pins[n]);
    }
}

esp_err_t solarpds_card_start(void)
{
    leave_the_display();
    sdmmc_host_t host = SDSPI_HOST_DEFAULT();
    spi_bus_config_t bus = {
        .sclk_io_num = PIN_SCK,
        .miso_io_num = PIN_MISO,
        .mosi_io_num = PIN_MOSI,
        .quadwp_io_num = -1,
        .quadhd_io_num = -1,
        .max_transfer_sz = 8192,
    };
    sdspi_device_config_t slot = SDSPI_DEVICE_CONFIG_DEFAULT();
    slot.gpio_cs = PIN_CS;
    slot.host_id = host.slot;
    sdspi_dev_handle_t device;
    ESP_RETURN_ON_ERROR(spi_bus_initialize(host.slot, &bus, SPI_DMA_CH_AUTO), TAG, "the SPI bus");
    ESP_RETURN_ON_ERROR(sdspi_host_init(), TAG, "SPI for a card");
    ESP_RETURN_ON_ERROR(sdspi_host_init_device(&slot, &device), TAG, "the card's pins");
    host.slot = device;
    host.do_transaction = command;

    static sdmmc_card_t found;
    ESP_RETURN_ON_ERROR(sdmmc_card_init(&host, &found), TAG, "no card answers");
    ESP_RETURN_ON_FALSE(found.csd.sector_size == SECTOR, ESP_ERR_NOT_SUPPORTED, TAG, "its sectors");
    card = &found;
    hold_in_sleep();
    use.megabytes = (unsigned long long)found.csd.capacity * SECTOR / 1000000;
    use.khz = found.real_freq_khz;
    ESP_LOGI(TAG, "%lu MB, %lu kHz", use.megabytes, use.khz);
    return ESP_OK;
}

void solarpds_card_use(struct solarpds_card_use *out)
{
    *out = use;
}

void solarpds_card_fail(uint32_t one_in, uint32_t times)
{
    fail_times = times;
    fail_one_in = one_in;
}

void solarpds_card_unread(uint32_t sector)
{
    unread = sector;
}

void solarpds_card_refuse(uint32_t seconds)
{
    refuse_until = esp_timer_get_time() + seconds * 1000000LL;
}

void solarpds_card_cut_after(uint32_t sectors, int left)
{
    cut_leaves = left;
    cut_after = sectors;
}

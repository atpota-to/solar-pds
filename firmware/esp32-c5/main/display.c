// The T-Dongle's display, its coloured LED and its button, and what the face waits for. What the
// display shows is drawn in Rust (`app/src/face.rs`), and when, is decided there (`show.rs`).
//
// The display shares two wires with the card. So it is asked nothing before the card listens to
// SPI, and then gets a picture in pieces that are short enough for the card not to wait long.
//
// The pins are from LilyGO's files for this board, as is what the display is told
// (github.com/Xinyuan-LilyGO/T-Dongle-C5: `include/pin_config.h` and `lib/lcd_st7735`).

#include <stdatomic.h>
#include <string.h>

#include "driver/gpio.h"
#include "driver/sdspi_host.h"
#include "driver/spi_master.h"
#include "esp_check.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_rom_sys.h"
#include "esp_sleep.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "sdkconfig.h"

#include "solarpds.h"

#if CONFIG_SOLARPDS_BOARD_T_DONGLE

#define PIN_CS 10
#define PIN_DATA 3 // high for data, low for a command
#define PIN_RESET 1
#define PIN_LIGHT 0
#define LIGHT_ON 0 // the level that lights it
#define PIN_LED_CLOCK 4
#define PIN_LED_DATA 5
#define PIN_BUTTON 28 // the one that is called BOOT: low while it is pressed

// The picture, and where the display has it in its memory, which is larger than the glass.
#define WIDTH 160
#define HEIGHT 80
#define LEFT 1
#define ABOVE 26
// So that the picture is upright with the plug to one side, and red is red: rows and columns
// change places, the rows run backwards, and blue comes before red.
#define TURNED 0xa8
// The same with the plug to the other side: rows and columns both run the other way. The display's
// memory is as much wider than the glass at one edge as at the other, so the place stays.
#define TURNED_ROUND (TURNED ^ 0xc0)
#define HERTZ (20 * 1000 * 1000)
// So many rows go at once: 2,560 bytes, for which the card waits about a thousandth of a second.
#define ROWS 8
#define ROW (WIDTH * 2)

static const char *TAG = "display";
static spi_device_handle_t panel;
static uint8_t *piece; // what goes to the display, where the hardware can fetch it
static bool awake, lit;

static SemaphoreHandle_t happened;
static atomic_uint what; // has happened, of `enum solarpds_news`
static bool has_button;
static volatile bool is_down; // whether the button was down when it was last looked at

static void out(int pin, int level)
{
    gpio_set_level(pin, level);
    const gpio_config_t as = {.pin_bit_mask = 1ULL << pin, .mode = GPIO_MODE_OUTPUT};
    gpio_config(&as);
    gpio_set_level(pin, level);
    // While the chip sleeps, ESP-IDF lets go of its pins. These it is to hold.
    gpio_sleep_sel_dis(pin);
}

static void led_byte(uint8_t byte)
{
    for (int bit = 7; bit >= 0; bit--) {
        gpio_set_level(PIN_LED_DATA, byte >> bit & 1);
        esp_rom_delay_us(1);
        gpio_set_level(PIN_LED_CLOCK, 1);
        esp_rom_delay_us(1);
        gpio_set_level(PIN_LED_CLOCK, 0);
    }
}

// The LED is an APA102: it keeps what it was told last. It is told a beginning, how bright it is
// to be, of 31, then blue, green and red, and an end.
void solarpds_led(bool on)
{
    const uint8_t dim_yellow[] = {0xe0 | 1, 0, 110, 255}, off[] = {0xe0, 0, 0, 0};
    const uint8_t *colour = on ? dim_yellow : off;
    for (int n = 0; n < 12; n++) {
        led_byte(n / 4 == 1 ? colour[n - 4] : 0);
    }
}

void solarpds_display_quiet(void)
{
    out(PIN_CS, 1);
    out(PIN_LIGHT, !LIGHT_ON);
    out(PIN_LED_CLOCK, 0);
    out(PIN_LED_DATA, 0);
    solarpds_led(false);
}

// Sends what is in `piece`.
static esp_err_t send(bool data, size_t count)
{
    gpio_set_level(PIN_DATA, data);
    spi_transaction_t transaction = {.length = 8 * count, .tx_buffer = piece};
    return spi_device_polling_transmit(panel, &transaction);
}

// Sends a command, and what belongs to it.
static esp_err_t tell(uint8_t command, const uint8_t *with, size_t count)
{
    piece[0] = command;
    esp_err_t error = send(false, 1);
    if (error == ESP_OK && count) {
        memcpy(piece, with, count);
        error = send(true, count);
    }
    return error;
}

// The commands, by the names that the display's makers have for them.
enum {
    SWRESET = 0x01, SLPIN = 0x10, SLPOUT = 0x11, NORON = 0x13, INVON = 0x21, DISPOFF = 0x28,
    DISPON = 0x29, CASET = 0x2a, RASET = 0x2b, RAMWR = 0x2c, MADCTL = 0x36, COLMOD = 0x3a,
};

// What it is told once: its voltages and timing, as in LilyGO's files, and how the pixels come.
static const struct {
    uint8_t command, count, with[16];
} beginning[] = {
    {0xb1, 3, {0x01, 0x2c, 0x2d}},
    {0xb2, 3, {0x01, 0x2c, 0x2d}},
    {0xb3, 6, {0x01, 0x2c, 0x2d, 0x01, 0x2c, 0x2d}},
    {0xb4, 1, {0x07}},
    {0xc0, 3, {0xa2, 0x02, 0x84}},
    {0xc1, 1, {0xc5}},
    {0xc2, 2, {0x0a, 0x00}},
    {0xc3, 2, {0x8a, 0x2a}},
    {0xc4, 2, {0x8a, 0xee}},
    {0xc5, 1, {0x0e}},
    {INVON, 0, {}},
    {COLMOD, 1, {0x05}}, // 16 bits a pixel
    {0xe0, 16, {0x02, 0x1c, 0x07, 0x12, 0x37, 0x32, 0x29, 0x2d,
                0x29, 0x25, 0x2b, 0x39, 0x00, 0x01, 0x03, 0x10}},
    {0xe1, 16, {0x03, 0x1d, 0x07, 0x06, 0x2e, 0x2c, 0x29, 0x2d,
                0x2e, 0x2e, 0x37, 0x3f, 0x00, 0x00, 0x02, 0x10}},
    {NORON, 0, {}},
};

static void rest(uint32_t ms)
{
    vTaskDelay(pdMS_TO_TICKS(ms));
}

static esp_err_t start_panel(bool round)
{
    const uint8_t turned = round ? TURNED_ROUND : TURNED;
    const spi_device_interface_config_t as = {
        .mode = 0,
        .clock_speed_hz = HERTZ,
        .spics_io_num = PIN_CS,
        .queue_size = 1,
        .flags = SPI_DEVICE_HALFDUPLEX,
    };
    piece = heap_caps_malloc(ROWS * ROW, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    ESP_RETURN_ON_FALSE(piece, ESP_ERR_NO_MEM, TAG, "no memory");
    out(PIN_DATA, 1);
    out(PIN_RESET, 1);
    ESP_RETURN_ON_ERROR(spi_bus_add_device(SDSPI_DEFAULT_HOST, &as, &panel), TAG, "its SPI");
    gpio_sleep_sel_dis(PIN_CS);
    rest(100);
    gpio_set_level(PIN_RESET, 0);
    rest(100);
    gpio_set_level(PIN_RESET, 1);
    rest(120);
    ESP_RETURN_ON_ERROR(tell(SWRESET, NULL, 0), TAG, "resetting it");
    rest(150);
    ESP_RETURN_ON_ERROR(tell(SLPOUT, NULL, 0), TAG, "waking it");
    rest(255);
    for (size_t n = 0; n < sizeof beginning / sizeof *beginning; n++) {
        ESP_RETURN_ON_ERROR(tell(beginning[n].command, beginning[n].with, beginning[n].count), TAG,
                            "setting it up");
    }
    ESP_RETURN_ON_ERROR(tell(MADCTL, &turned, 1), TAG, "turning it");
    rest(10);
    awake = true;
    return ESP_OK;
}

// The button went down, or up again. `solarpds_wait` has this called at the next of the two, and
// not again and again while somebody leans on it.
static void moved(void *unused)
{
    BaseType_t someone_waits = pdFALSE;
    gpio_intr_disable(PIN_BUTTON);
    is_down = !is_down;
    if (is_down) {
        atomic_fetch_or(&what, NEWS_BUTTON);
    }
    xSemaphoreGiveFromISR(happened, &someone_waits);
    portYIELD_FROM_ISR(someone_waits);
}

// It wakes the chip too, for which it has to be a level: a change is not seen in its sleep.
static esp_err_t start_button(void)
{
    const gpio_config_t as = {
        .pin_bit_mask = 1ULL << PIN_BUTTON,
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
    };
    ESP_RETURN_ON_ERROR(gpio_config(&as), TAG, "the button's pin");
    gpio_sleep_sel_dis(PIN_BUTTON);
    esp_err_t error = gpio_install_isr_service(0);
    // Somebody may have done that already.
    ESP_RETURN_ON_FALSE(error == ESP_OK || error == ESP_ERR_INVALID_STATE, error, TAG, "interrupts");
    ESP_RETURN_ON_ERROR(gpio_isr_handler_add(PIN_BUTTON, moved, NULL), TAG, "the button");
    ESP_RETURN_ON_ERROR(esp_sleep_enable_gpio_wakeup(), TAG, "waking by it");
    has_button = true;
    return ESP_OK;
}

esp_err_t solarpds_face_start(bool screen, bool round)
{
    static StaticSemaphore_t place;
    happened = xSemaphoreCreateBinaryStatic(&place); // which cannot fail
    if (screen) {
        ESP_RETURN_ON_ERROR(start_panel(round), TAG, "the display");
        ESP_RETURN_ON_ERROR(start_button(), TAG, "the button");
    }
    return ESP_OK;
}

esp_err_t solarpds_screen_show(const uint8_t *picture)
{
    if (!awake) {
        ESP_RETURN_ON_ERROR(tell(SLPOUT, NULL, 0), TAG, "waking it");
        rest(120);
        awake = true;
    }
    for (int row = 0; row < HEIGHT; row += ROWS) {
        const uint8_t columns[] = {0, LEFT, 0, LEFT + WIDTH - 1};
        const uint8_t rows[] = {0, ABOVE + row, 0, ABOVE + row + ROWS - 1};
        ESP_RETURN_ON_ERROR(tell(CASET, columns, sizeof columns), TAG, "columns");
        ESP_RETURN_ON_ERROR(tell(RASET, rows, sizeof rows), TAG, "rows");
        ESP_RETURN_ON_ERROR(tell(RAMWR, picture + row * ROW, ROWS * ROW), TAG, "pixels");
    }
    if (!lit) {
        ESP_RETURN_ON_ERROR(tell(DISPON, NULL, 0), TAG, "switching it on");
        gpio_set_level(PIN_LIGHT, LIGHT_ON);
        lit = true;
    }
    return ESP_OK;
}

void solarpds_screen_dark(void)
{
    gpio_set_level(PIN_LIGHT, !LIGHT_ON);
    if (awake) {
        tell(DISPOFF, NULL, 0);
        tell(SLPIN, NULL, 0);
        // It must not be woken sooner than this after it was told to sleep.
        rest(120);
        lit = awake = false;
    }
}

void solarpds_news(uint32_t of)
{
    atomic_fetch_or(&what, of);
    if (happened) {
        xSemaphoreGive(happened);
    }
}

uint32_t solarpds_wait(uint32_t ms)
{
    if (has_button) {
        gpio_intr_disable(PIN_BUTTON);
        bool down = gpio_get_level(PIN_BUTTON) == 0;
        if (down && !is_down) {
            solarpds_news(NEWS_BUTTON); // just now, and `moved` has not heard of it
        }
        is_down = down;
        // By the other of its two levels than the one that it has.
        gpio_wakeup_enable(PIN_BUTTON, is_down ? GPIO_INTR_HIGH_LEVEL : GPIO_INTR_LOW_LEVEL);
        gpio_intr_enable(PIN_BUTTON);
    }
    TickType_t ticks = ms == UINT32_MAX ? portMAX_DELAY
                                        : (uint64_t)ms * configTICK_RATE_HZ / 1000 + 1;
    xSemaphoreTake(happened, ticks);
    return atomic_exchange(&what, 0);
}

bool solarpds_button_is_down(void)
{
    return has_button && gpio_get_level(PIN_BUTTON) == 0;
}

#else // The XIAO has neither a display nor such an LED.

void solarpds_display_quiet(void) {}
void solarpds_led(bool on) {}
esp_err_t solarpds_face_start(bool screen, bool round)
{
    return ESP_ERR_NOT_SUPPORTED;
}
esp_err_t solarpds_screen_show(const uint8_t *picture)
{
    return ESP_ERR_NOT_SUPPORTED;
}
void solarpds_screen_dark(void) {}
void solarpds_news(uint32_t of) {}
uint32_t solarpds_wait(uint32_t ms)
{
    return 0;
}
bool solarpds_button_is_down(void)
{
    return false;
}

#endif

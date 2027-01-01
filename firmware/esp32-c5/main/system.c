// A few small files that Linux has and the crates read, made up here as they are opened: which
// name servers there are, how long the machine has run, which of its starts this is, and what
// the page about the box shows. So nothing in the crates has to know of the chip.

#include <inttypes.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/errno.h>
#include <sys/fcntl.h>

#include "esp_check.h"
#include "esp_heap_caps.h"
#include "esp_netif.h"
#include "esp_netif_sntp.h"
#include "esp_random.h"
#include "esp_sntp.h"
#include "esp_timer.h"
#include "esp_vfs.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"

#include "solarpds.h"

#define OPEN 8 // at once

struct text {
    size_t length;
    size_t at;
    char bytes[256];
};

static const char *TAG = "system";
static struct text *texts[OPEN];
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static uint32_t start[4]; // a number that no other start has

static void say(struct text *text, const char *format, ...)
{
    va_list args;
    va_start(args, format);
    int size = vsnprintf(text->bytes + text->length, sizeof text->bytes - text->length, format, args);
    va_end(args);
    if (size > 0 && text->length + size < sizeof text->bytes) {
        text->length += size;
    }
}

static void name_servers(struct text *text)
{
    esp_netif_t *network = esp_netif_get_default_netif();
    for (int which = ESP_NETIF_DNS_MAIN; network && which < ESP_NETIF_DNS_MAX; which++) {
        esp_netif_dns_info_t dns;
        if (esp_netif_get_dns_info(network, which, &dns) == ESP_OK
            && dns.ip.type == ESP_IPADDR_TYPE_V4 && dns.ip.u_addr.ip4.addr) {
            say(text, "nameserver " IPSTR "\n", IP2STR(&dns.ip.u_addr.ip4));
        }
    }
}

static void uptime(struct text *text)
{
    int64_t hundredths = esp_timer_get_time() / 10000;
    say(text, "%" PRId64 ".%02d 0.00\n", hundredths / 100, (int)(hundredths % 100));
}

static void this_start(struct text *text)
{
    say(text, "%08" PRIx32 "-%04x-%04x-%04x-%04x%08" PRIx32 "\n", start[0],
        (unsigned)(start[1] >> 16), (unsigned)(start[1] & 0xffff), (unsigned)(start[2] >> 16),
        (unsigned)(start[2] & 0xffff), start[3]);
}

static void board(struct text *text)
{
#if CONFIG_SOLARPDS_BOARD_XIAO
    say(text, "Seeed Studio XIAO ESP32-C5");
#else
    say(text, "LilyGO T-Dongle-C5");
#endif
}

// Both kinds of RAM together, in units of 1024 bytes.
static void memory(struct text *text)
{
    say(text, "MemTotal: %u kB\nMemAvailable: %u kB\n",
        (unsigned)heap_caps_get_total_size(MALLOC_CAP_8BIT) / 1024,
        (unsigned)heap_caps_get_free_size(MALLOC_CAP_8BIT) / 1024);
}

static void own_memory(struct text *text)
{
    say(text, "VmRSS: %u kB\n",
        (unsigned)(heap_caps_get_total_size(MALLOC_CAP_8BIT)
                   - heap_caps_get_free_size(MALLOC_CAP_8BIT)) / 1024);
}

static const struct {
    const char *path;
    void (*make)(struct text *);
} files[] = {
    {"/etc/resolv.conf", name_servers},
    {"/proc/uptime", uptime},
    {"/proc/sys/kernel/random/boot_id", this_start},
    {"/proc/device-tree/model", board},
    {"/proc/meminfo", memory},
    {"/proc/self/status", own_memory},
};

static int system_open(void *folder, const char *path, int flags, int mode)
{
    size_t length = strlen(folder);
    for (size_t i = 0; i < sizeof files / sizeof *files; i++) {
        if (strncmp(files[i].path, folder, length) != 0 || strcmp(files[i].path + length, path) != 0) {
            continue;
        }
        if ((flags & O_ACCMODE) != O_RDONLY) {
            errno = EACCES;
            return -1;
        }
        struct text *text = calloc(1, sizeof *text);
        if (!text) {
            errno = ENOMEM;
            return -1;
        }
        files[i].make(text);
        pthread_mutex_lock(&lock);
        int fd = 0;
        while (fd < OPEN && texts[fd]) {
            fd++;
        }
        if (fd < OPEN) {
            texts[fd] = text;
        }
        pthread_mutex_unlock(&lock);
        if (fd == OPEN) {
            free(text);
            errno = ENFILE;
            return -1;
        }
        return fd;
    }
    errno = ENOENT;
    return -1;
}

static ssize_t system_read(void *folder, int fd, void *to, size_t size)
{
    struct text *text = texts[fd];
    size_t left = text->length - text->at;
    size = size < left ? size : left;
    memcpy(to, text->bytes + text->at, size);
    text->at += size;
    return size;
}

static int system_close(void *folder, int fd)
{
    pthread_mutex_lock(&lock);
    struct text *text = texts[fd];
    texts[fd] = NULL;
    pthread_mutex_unlock(&lock);
    free(text);
    return 0;
}

static const esp_vfs_fs_ops_t ops = {
    .open_p = system_open,
    .read_p = system_read,
    .close_p = system_close,
};

esp_err_t solarpds_system_start(void)
{
    esp_fill_random(start, sizeof start);
    int flags = ESP_VFS_FLAG_CONTEXT_PTR | ESP_VFS_FLAG_STATIC | ESP_VFS_FLAG_READONLY_FS;
    ESP_RETURN_ON_ERROR(esp_vfs_register_fs("/etc", &ops, flags, "/etc"), TAG, "/etc");
    return esp_vfs_register_fs("/proc", &ops, flags, "/proc");
}

// Nothing here was written before this day, 29 December 2026, so it is not earlier.
#define EARLIEST 1798502400
// What a server that does not know the time says, a zero, is read as this, in February 2036.
#define NO_TIME 2085978496
#define DAY 86400
// How far off a clock may be that has been set before, in seconds. More has to be said twice.
#define FAR 300

static SemaphoreHandle_t answered;
static bool known; // whether a time server has said what time it is
static bool odd;   // whether it has answered since it was asked, but not with a time
static esp_timer_handle_t again; // asks once more, from a thread that is not the network's

static void ask_again(void *unused)
{
    sntp_restart();
}

// Called with the answer of a time server, in place of ESP-IDF's own, which takes any time.
// Whether the answer is one to what was asked, lwIP has looked at: see `CMakeLists.txt`.
void sntp_sync_time(struct timeval *said)
{
    static int64_t off_before;
    struct timeval now;
    gettimeofday(&now, NULL);
    int64_t off = (int64_t)said->tv_sec - now.tv_sec;
    if (said->tv_sec < EARLIEST || (said->tv_sec >= NO_TIME && said->tv_sec < NO_TIME + DAY)) {
        ESP_LOGW(TAG, "the time server does not know the time: it says %lld", (int64_t)said->tv_sec);
        odd = true;
        return;
    }
    if (known && llabs(off) > FAR && llabs(off - off_before) > FAR) {
        ESP_LOGW(TAG, "by the time server the clock is off by %lld seconds, so it is asked again", off);
        off_before = off;
        esp_timer_start_once(again, 2 * 1000 * 1000);
        return;
    }
    settimeofday(said, NULL);
    known = true;
    off_before = 0;
    xSemaphoreGive(answered);
}

bool solarpds_time_said(int64_t unix_seconds)
{
    struct timeval now = {.tv_sec = unix_seconds};
    return !known && unix_seconds >= EARLIEST && settimeofday(&now, NULL) == 0;
}

int solarpds_ask_time(const char *server, uint32_t wait_ms)
{
    static char name[128]; // it is asked again every hour, by this name
    if (!name[0]) {
        if (strlen(server) >= sizeof name) {
            return ESP_ERR_INVALID_ARG;
        }
        answered = xSemaphoreCreateBinary();
        ESP_RETURN_ON_FALSE(answered, ESP_ERR_NO_MEM, TAG, "no memory");
        const esp_timer_create_args_t of_it = {.callback = ask_again, .name = "the time"};
        ESP_RETURN_ON_ERROR(esp_timer_create(&of_it, &again), TAG, "the time");
        strcpy(name, server);
        esp_sntp_config_t config = ESP_NETIF_SNTP_DEFAULT_CONFIG(name);
        config.wait_for_sync = false;
        ESP_RETURN_ON_ERROR(esp_netif_sntp_init(&config), TAG, "the time");
    } else {
        xSemaphoreTake(answered, 0); // an earlier answer
        odd = false;
        sntp_restart();
    }
    if (xSemaphoreTake(answered, pdMS_TO_TICKS(wait_ms))) {
        return ESP_OK;
    }
    return odd ? ESP_ERR_INVALID_RESPONSE : ESP_ERR_TIMEOUT;
}

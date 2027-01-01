// Starts the board: the card, then Rust, in a thread with a stack in the outside RAM.
//
// Nothing here or in Rust writes to the chip's own flash. While that is written the outside
// RAM cannot be reached, and a thread whose stack is there would crash.

#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <sys/select.h>
#include <sys/time.h>

#include "esp_attr.h"
#include "esp_freertos_hooks.h"
#include "esp_heap_caps.h"
#include "esp_netif.h"
#include "esp_pm.h"
#include "esp_private/esp_clk.h"
#include "esp_pthread.h"
#include "esp_system.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lwip/priv/tcp_priv.h"
#include "lwip/sockets.h"

#include "solarpds.h"

// What the first thread of Rust gets. Every other thread says for itself what it needs.
#define MAIN_STACK (256 * 1024)

static void *run(void *wrong)
{
    solarpds_main(wrong);
    return NULL;
}

// How often the chip has had nothing to do.
static volatile uint32_t idle;

static bool count_idle(void)
{
    idle++;
    return true;
}

// What the next start is for, in memory that keeps what it has while the chip starts again. After
// the power came it has anything, so a number is told from that by what is added.
#define ADDED 0x501a7000
static RTC_NOINIT_ATTR uint32_t next;
static enum solarpds_start started_for;

void app_main(void)
{
    if (esp_reset_reason() == ESP_RST_SW && next >= ADDED && next <= ADDED + AFTER_SETUP) {
        started_for = next - ADDED;
    }
    next = 0;

    // For every thread made from here on: its stack is in the outside RAM.
    esp_pthread_cfg_t threads = esp_pthread_get_default_config();
    threads.stack_size = MAIN_STACK;
    threads.stack_alloc_caps = MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT;
    threads.inherit_cfg = true;
    ESP_ERROR_CHECK(esp_pthread_set_cfg(&threads));

    esp_register_freertos_idle_hook_for_cpu(count_idle, 0);

    pthread_t thread;
    const char *wrong = NULL; // for the display
    ESP_ERROR_CHECK(solarpds_system_start());
    if (solarpds_card_start() != ESP_OK) {
        wrong = "no card";
    } else if (solarpds_volume_start() != ESP_OK || solarpds_files_start(CARD) != ESP_OK) {
        wrong = "the card cannot be read";
    }
    if (wrong) {
        printf("DONE: failed, no card\n");
    }
    if (pthread_create(&thread, NULL, run, (void *)wrong) != 0) {
        printf("DONE: failed, no thread\n");
        solarpds_restart();
    }
}

void solarpds_restart(void)
{
    // After a start of this kind the screen is dark again and again, and what is wrong is only on it
    // until the next. Otherwise it is read for the first time, and gets all its time.
    int seconds = started_for == ANEW || started_for == ANEW_AND_SHUT ? 10 : 20;
    printf("starting again in %d seconds\n", seconds);
    vTaskDelay(pdMS_TO_TICKS(1000 * seconds));
    // Somebody who holds the button may be asking for the setup. The thread that has the button then
    // starts the chip for that, and has half a second for it once it is let go.
    for (int up = 0; up < 2; up++) {
        if (solarpds_button_is_down()) {
            up = -1;
        }
        vTaskDelay(pdMS_TO_TICKS(500));
    }
    // Once the setup was shut it does not open by itself until the power was gone.
    bool is_shut = started_for == SETUP_SHUT || started_for == ANEW_AND_SHUT;
    solarpds_restart_for(is_shut ? ANEW_AND_SHUT : ANEW);
}

void solarpds_restart_for(enum solarpds_start what)
{
    solarpds_files_end();
    // The chip may look at the button as it starts, and if that is down wait for another program.
    while (solarpds_button_is_down()) {
        vTaskDelay(pdMS_TO_TICKS(10));
    }
    next = ADDED + what;
    esp_restart();
}

enum solarpds_start solarpds_started_for(void)
{
    return started_for;
}

int solarpds_save_power(bool sleep)
{
    // What reaches the card or the radio keeps it at the speed that this needs.
    const esp_pm_config_t config = {
        .max_freq_mhz = CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ,
        .min_freq_mhz = esp_clk_xtal_freq() / 1000000,
        .light_sleep_enable = sleep,
    };
    return esp_pm_configure(&config);
}

// The stack of a thread that has ended is given back when the chip has nothing else to do.
// With a hundred connections a second that is not soon enough, and the stacks of threads
// that are gone fill the outside RAM. So whoever starts one while little is left waits until
// the chip has been idle twice, by when they have all been given back, or for a second. The
// linker puts this in place of Rust's calls (`main/CMakeLists.txt`).
#define ENOUGH (3 * 1024 * 1024)
int __real_pthread_create(pthread_t *, const pthread_attr_t *, void *(*)(void *), void *);
int __wrap_pthread_create(pthread_t *thread, const pthread_attr_t *attr, void *(*start)(void *),
                          void *arg)
{
    uint32_t before = idle;
    for (int waited = 0; waited < 1000; waited += 5) {
        if (heap_caps_get_free_size(MALLOC_CAP_SPIRAM) >= ENOUGH || idle - before >= 2) {
            break;
        }
        vTaskDelay(pdMS_TO_TICKS(5));
    }
    return __real_pthread_create(thread, attr, start, arg);
}

static void look(struct solarpds_heap *heap, uint32_t caps)
{
    heap->free = heap_caps_get_free_size(caps);
    heap->lowest = heap_caps_get_minimum_free_size(caps);
    heap->largest = heap_caps_get_largest_free_block(caps);
}

void solarpds_heap(struct solarpds_heap *on_chip, struct solarpds_heap *outside)
{
    look(on_chip, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    look(outside, MALLOC_CAP_SPIRAM);
}

uint32_t solarpds_stack_left(void)
{
    return uxTaskGetStackHighWaterMark(NULL) * sizeof(StackType_t);
}

static esp_err_t count_connections(void *count)
{
    for (const struct tcp_pcb *one = tcp_active_pcbs; one; one = one->next) {
        ++*(uint32_t *)count;
    }
    for (const struct tcp_pcb *one = tcp_tw_pcbs; one; one = one->next) {
        ++*(uint32_t *)count;
    }
    return ESP_OK;
}

void solarpds_open(uint32_t *files, uint32_t *sockets, uint32_t *connections)
{
    *files = *sockets = *connections = 0;
    for (int fd = 0; fd < FD_SETSIZE; fd++) {
        if (fcntl(fd, F_GETFL) != -1) {
            ++*(fd < LWIP_SOCKET_OFFSET ? files : sockets);
        }
    }
    esp_netif_tcpip_exec(count_connections, connections); // the lists are for that thread alone
}

int solarpds_set_clock(int64_t unix_seconds)
{
    struct timeval now = {.tv_sec = unix_seconds};
    return settimeofday(&now, NULL);
}

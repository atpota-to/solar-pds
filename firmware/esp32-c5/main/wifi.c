// Joins a Wi-Fi network, and joins it again whenever it is lost.

#include <string.h>

#include "esp_check.h"
#include "esp_event.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"

#include "solarpds.h"

#define HAS_ADDRESS BIT0

static const char *TAG = "wifi";
static EventGroupHandle_t state;
static esp_ip4_addr_t address;

static void on_event(void *arg, esp_event_base_t base, int32_t id, void *data)
{
    if (base == WIFI_EVENT && id == WIFI_EVENT_STA_START) {
        esp_wifi_connect();
    } else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
        const wifi_event_sta_disconnected_t *event = data;
        ESP_LOGW(TAG, "not connected (reason %d), trying again", event->reason);
        xEventGroupClearBits(state, HAS_ADDRESS);
        esp_wifi_connect();
    } else if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
        address = ((const ip_event_got_ip_t *)data)->ip_info.ip;
        xEventGroupSetBits(state, HAS_ADDRESS);
    }
}

static esp_err_t start(const char *ssid, const char *password)
{
    state = xEventGroupCreate();
    ESP_RETURN_ON_FALSE(state, ESP_ERR_NO_MEM, TAG, "no memory");
    ESP_RETURN_ON_ERROR(esp_netif_init(), TAG, "netif");
    ESP_RETURN_ON_ERROR(esp_event_loop_create_default(), TAG, "events");
    esp_netif_t *station = esp_netif_create_default_wifi_sta();
    ESP_RETURN_ON_FALSE(station, ESP_FAIL, TAG, "station");
    // The name that a router lists it under.
    ESP_RETURN_ON_ERROR(esp_netif_set_hostname(station, "solarpds"), TAG, "its name");
    wifi_init_config_t init = WIFI_INIT_CONFIG_DEFAULT();
    ESP_RETURN_ON_ERROR(esp_wifi_init(&init), TAG, "init");
    ESP_RETURN_ON_ERROR(
        esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID, on_event, NULL), TAG, "events");
    ESP_RETURN_ON_ERROR(
        esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP, on_event, NULL), TAG, "events");

    wifi_config_t config = { .sta = { .threshold.authmode = WIFI_AUTH_WPA2_PSK } };
    // The longest of either fills its field and has no zero after it.
    ESP_RETURN_ON_FALSE(strlen(ssid) <= sizeof config.sta.ssid
                            && strlen(password) <= sizeof config.sta.password,
                        ESP_ERR_INVALID_ARG, TAG, "the name or password is too long");
    memcpy(config.sta.ssid, ssid, strlen(ssid));
    memcpy(config.sta.password, password, strlen(password));
    ESP_RETURN_ON_ERROR(esp_wifi_set_mode(WIFI_MODE_STA), TAG, "mode");
    ESP_RETURN_ON_ERROR(esp_wifi_set_config(WIFI_IF_STA, &config), TAG, "config");
    return esp_wifi_start();
}

int solarpds_wifi_join(const char *ssid, const char *password, uint32_t wait_ms, uint8_t ip[4])
{
    if (!state) {
        esp_err_t error = start(ssid, password);
        if (error != ESP_OK) {
            return error;
        }
    }
    EventBits_t bits =
        xEventGroupWaitBits(state, HAS_ADDRESS, pdFALSE, pdTRUE, pdMS_TO_TICKS(wait_ms));
    if (!(bits & HAS_ADDRESS)) {
        return ESP_ERR_TIMEOUT;
    }
    memcpy(ip, &address.addr, 4);
    return 0;
}

void solarpds_wifi_awake(bool awake)
{
    // The second is ESP-IDF's default.
    esp_wifi_set_ps(awake ? WIFI_PS_NONE : WIFI_PS_MIN_MODEM);
}

// The radio: what networks there are, joining one, and whether that is lost. Which one is joined,
// and what is done when it is lost, is for Rust to say: `app/src/which.rs`. And a network of the
// board's own, while it is set up: `app/src/portal.rs`.

#include <string.h>

#include "esp_check.h"
#include "esp_event.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"

#include "solarpds.h"

#define LET_IN BIT0      // by an access point
#define HAS_ADDRESS BIT1
#define NEW_ADDRESS BIT2 // since somebody asked
#define LOST BIT3        // or not let in
#define NO_USE BIT4      // as somebody says

// How long it may take to leave a network.
#define LEAVING pdMS_TO_TICKS(3000)

static const char *TAG = "wifi";
static EventGroupHandle_t state;
static esp_ip4_addr_t address;
static uint8_t reason; // why it was last lost
static uint8_t guest[6]; // whoever last got an address in the board's own network
static volatile bool had_guest;

static void on_event(void *arg, esp_event_base_t base, int32_t id, void *data)
{
    if (base == WIFI_EVENT && id == WIFI_EVENT_STA_CONNECTED) {
        xEventGroupSetBits(state, LET_IN);
    } else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
        reason = ((const wifi_event_sta_disconnected_t *)data)->reason;
        ESP_LOGW(TAG, "not connected (reason %d)", reason);
        xEventGroupClearBits(state, LET_IN | HAS_ADDRESS);
        xEventGroupSetBits(state, LOST);
    } else if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
        address = ((const ip_event_got_ip_t *)data)->ip_info.ip;
        xEventGroupSetBits(state, HAS_ADDRESS | NEW_ADDRESS);
    } else if (base == IP_EVENT && id == IP_EVENT_STA_LOST_IP
               && (xEventGroupGetBits(state) & HAS_ADDRESS)) {
        // It is still let in, and the address ran out: whoever gives them is gone.
        ESP_LOGW(TAG, "no address any more");
        esp_wifi_disconnect();
    } else if (base == IP_EVENT && id == IP_EVENT_ASSIGNED_IP_TO_CLIENT) {
        memcpy(guest, ((const ip_event_assigned_ip_to_client_t *)data)->mac, sizeof guest);
        had_guest = true;
    }
}

int solarpds_wifi_start(void)
{
    if (state) {
        return ESP_OK;
    }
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
        esp_event_handler_register(IP_EVENT, ESP_EVENT_ANY_ID, on_event, NULL), TAG, "events");
    ESP_RETURN_ON_ERROR(esp_wifi_set_mode(WIFI_MODE_STA), TAG, "mode");
    return esp_wifi_start();
}

int solarpds_wifi_look(struct solarpds_seen *out, int most)
{
    const wifi_scan_config_t all = {
        .show_hidden = true,
        // On most channels of 5 GHz it only listens, for this long. An access point says ten times
        // a second that it is there. One that is missed is there for the next look, some seconds later.
        .scan_time = { .active = { .max = 120 }, .passive = 120 },
        .max_scan_ap_num = most,
    };
    // It can look from inside a network, and go back to that one's channel in between. In the
    // emulator it heard nothing of that network any more after that, and did not notice.
    if (xEventGroupGetBits(state) & LET_IN) {
        solarpds_wifi_leave();
    }
    esp_err_t error = esp_wifi_scan_start(&all, true);
    if (error != ESP_OK) {
        ESP_LOGW(TAG, "looking: %s", esp_err_to_name(error));
        return 0;
    }
    int count = 0;
    wifi_ap_record_t one; // the strongest first
    while (count < most && esp_wifi_scan_get_ap_record(&one) == ESP_OK) {
        struct solarpds_seen *seen = &out[count++];
        memcpy(seen->name, one.ssid, sizeof seen->name);
        memcpy(seen->bssid, one.bssid, sizeof seen->bssid);
        seen->channel = one.primary;
        seen->signal = one.rssi;
        seen->fits = one.authmode == WIFI_AUTH_WPA2_PSK || one.authmode == WIFI_AUTH_WPA_WPA2_PSK
            || one.authmode == WIFI_AUTH_WPA3_PSK || one.authmode == WIFI_AUTH_WPA2_WPA3_PSK;
    }
    esp_wifi_clear_ap_list();
    return count;
}

void solarpds_wifi_leave(void)
{
    xEventGroupClearBits(state, LOST);
    if (esp_wifi_disconnect() == ESP_OK) {
        xEventGroupWaitBits(state, LOST, pdFALSE, pdFALSE, LEAVING);
    }
}

int solarpds_wifi_join(const char *ssid, const char *password, struct solarpds_seen *at,
                       uint32_t wait_ms)
{
    wifi_config_t config = { .sta = {
        // If it is not said which, all there are of this name are looked at for the strongest.
        .scan_method = at->channel ? WIFI_FAST_SCAN : WIFI_ALL_CHANNEL_SCAN,
        .sort_method = WIFI_CONNECT_AP_BY_SIGNAL,
        .threshold.authmode = WIFI_AUTH_WPA2_PSK,
        .bssid_set = at->channel != 0,
        .channel = at->channel,
    } };
    // The longest of either fills its field and has no zero after it.
    ESP_RETURN_ON_FALSE(strlen(ssid) <= sizeof config.sta.ssid
                            && strlen(password) <= sizeof config.sta.password,
                        ESP_ERR_INVALID_ARG, TAG, "the name or password is too long");
    memcpy(config.sta.ssid, ssid, strlen(ssid));
    memcpy(config.sta.password, password, strlen(password));
    memcpy(config.sta.bssid, at->bssid, sizeof config.sta.bssid);
    ESP_RETURN_ON_ERROR(esp_wifi_set_config(WIFI_IF_STA, &config), TAG, "config");
    if (xEventGroupGetBits(state) & LET_IN) {
        solarpds_wifi_leave();
    }
    xEventGroupClearBits(state, LET_IN | HAS_ADDRESS | NEW_ADDRESS | LOST | NO_USE);
    ESP_RETURN_ON_ERROR(esp_wifi_connect(), TAG, "connect");

    EventBits_t bits = xEventGroupWaitBits(state, HAS_ADDRESS | LOST, pdFALSE, pdFALSE,
                                           pdMS_TO_TICKS(wait_ms));
    if (bits & LOST) {
        return reason;
    }
    if (!(bits & HAS_ADDRESS)) {
        solarpds_wifi_leave();
        return bits & LET_IN ? ESP_ERR_NOT_FOUND : ESP_ERR_TIMEOUT;
    }
    xEventGroupClearBits(state, NEW_ADDRESS);
    wifi_ap_record_t is_in;
    ESP_RETURN_ON_ERROR(esp_wifi_sta_get_ap_info(&is_in), TAG, "which it is");
    memcpy(at->bssid, is_in.bssid, sizeof at->bssid);
    at->channel = is_in.primary;
    at->signal = is_in.rssi;
    return ESP_OK;
}

int solarpds_wifi_wait(uint32_t wait_ms)
{
    TickType_t most = wait_ms == UINT32_MAX ? portMAX_DELAY : pdMS_TO_TICKS(wait_ms);
    EventBits_t bits =
        xEventGroupWaitBits(state, LOST | NEW_ADDRESS | NO_USE, pdFALSE, pdFALSE, most);
    xEventGroupClearBits(state, NEW_ADDRESS | NO_USE);
    return bits & LOST ? 1 : bits & NO_USE ? 2 : 0;
}

void solarpds_wifi_no_use(void)
{
    xEventGroupSetBits(state, NO_USE);
}

bool solarpds_wifi_address(uint8_t ip[4])
{
    memcpy(ip, &address.addr, 4);
    return state && (xEventGroupGetBits(state) & HAS_ADDRESS);
}

int solarpds_wifi_open(const char *ssid, const char *password, const uint8_t ip[4])
{
    // Phones that know WPA3 take that, and the others get in with WPA2. Those may say how they
    // protect what they say of the connection itself, and need not.
    wifi_config_t config = { .ap = {
        .ssid_len = strlen(ssid),
        .channel = 1, // of 2.4 GHz, which every phone has
        .max_connection = 6,
        .authmode = WIFI_AUTH_WPA2_WPA3_PSK,
        .sae_pwe_h2e = WPA3_SAE_PWE_BOTH,
        .pmf_cfg.capable = true,
    } };
    ESP_RETURN_ON_FALSE(strlen(ssid) <= sizeof config.ap.ssid
                            && strlen(password) < sizeof config.ap.password,
                        ESP_ERR_INVALID_ARG, TAG, "the name or password is too long");
    memcpy(config.ap.ssid, ssid, strlen(ssid));
    memcpy(config.ap.password, password, strlen(password));
    // What `esp_netif_create_default_wifi_ap` does, with another address than 192.168.4.1.
    esp_netif_ip_info_t at = { .netmask.addr = ESP_IP4TOADDR(255, 255, 255, 0) };
    memcpy(&at.ip.addr, ip, 4);
    at.gw = at.ip;
    esp_netif_inherent_config_t as = ESP_NETIF_INHERENT_DEFAULT_WIFI_AP();
    as.ip_info = &at;
    ESP_RETURN_ON_FALSE(esp_netif_create_wifi(WIFI_IF_AP, &as), ESP_FAIL, TAG, "access point");
    ESP_RETURN_ON_ERROR(esp_wifi_set_default_wifi_ap_handlers(), TAG, "its events");
    ESP_RETURN_ON_ERROR(esp_wifi_set_mode(WIFI_MODE_AP), TAG, "mode");
    ESP_RETURN_ON_ERROR(esp_wifi_set_config(WIFI_IF_AP, &config), TAG, "access point");
    // A phone that went away without a word is in the list for so many seconds after its last one.
    // A phone that sleeps in between has to be able to stay.
    return esp_wifi_set_inactive_time(WIFI_IF_AP, 120);
}

bool solarpds_wifi_has_guest(void)
{
    // Whoever only tries the password is in the list as well, and gets no address.
    wifi_sta_list_t all;
    if (!had_guest || esp_wifi_ap_get_sta_list(&all) != ESP_OK) {
        return false;
    }
    for (int n = 0; n < all.num; n++) {
        if (memcmp(all.sta[n].mac, guest, sizeof guest) == 0) {
            return true;
        }
    }
    return false;
}

void solarpds_wifi_awake(bool awake)
{
    // The second is ESP-IDF's default.
    esp_wifi_set_ps(awake ? WIFI_PS_NONE : WIFI_PS_MIN_MODEM);
}

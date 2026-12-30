# The start in C, and Rust's library linked in. `SOLARPDS_APP` is where that is.
idf_component_register(
    SRCS "main.c" "card.c" "display.c" "volume.c" "files.c" "mend.c" "system.c" "wifi.c" "gaps.c"
    REQUIRES esp_event esp_netif esp_pm esp_wifi esp_psram esp_timer fatfs heap lwip
             pthread sdmmc esp_driver_gpio esp_driver_sdspi esp_driver_spi vfs
    # All of it, since the linker has passed these by when it finds that Rust wants them.
    WHOLE_ARCHIVE)
add_prebuilt_library(solarpds_app "${SOLARPDS_APP}")
target_link_libraries(${COMPONENT_LIB} PRIVATE solarpds_app)
# The same for three that Rust's standard library asks for.
target_link_libraries(${COMPONENT_LIB} PRIVATE "-u poll"
    "-u lwip_getaddrinfo" "-u lwip_freeaddrinfo")
# See `main.c`.
target_link_libraries(${COMPONENT_LIB} PRIVATE "-Wl,--wrap=pthread_create")

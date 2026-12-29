// What `main/files.c`, `main/volume.c` and ESP-IDF's FatFs need of the rest of ESP-IDF, so that
// `test_files.c` can run them on a computer. Each of the headers that they name is this one:
// see `files` in `trials.py`.
#pragma once

#include <assert.h>
#include <dirent.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <sys/types.h>

typedef int esp_err_t;
#define ESP_OK 0
#define ESP_FAIL -1
#define ESP_ERR_NO_MEM 0x101
#define ESP_ERR_NOT_FOUND 0x105

#define ESP_LOGE(tag, ...) ((void)(tag))
#define ESP_LOGW(tag, ...) ((void)(tag))
#define ESP_RETURN_ON_ERROR(does, tag, ...) \
    do { esp_err_t error_ = (does); if (error_ != ESP_OK) { ESP_LOGE(tag); return error_; } } while (0)
#define ESP_RETURN_ON_FALSE(is_so, error, tag, ...) \
    do { if (!(is_so)) { ESP_LOGE(tag); return error; } } while (0)

#define MALLOC_CAP_DMA 1
#define MALLOC_CAP_INTERNAL 2
#define MALLOC_CAP_SPIRAM 4
#define heap_caps_malloc(size, where) malloc(size)
#define heap_caps_calloc(count, size, where) calloc(count, size)

uint32_t esp_rom_crc32_le(uint32_t crc, const uint8_t *from, uint32_t size);

// `ffconf.h` names these two for what FatFs is not built with here.
#define portTICK_PERIOD_MS 1
typedef void *SemaphoreHandle_t;
#define pdMS_TO_TICKS(ms) (ms)
#define vTaskDelay(ticks) ((void)(ticks))
typedef int TaskHandle_t;
extern TaskHandle_t task; // whose turn it is
#define xTaskGetCurrentTaskHandle() task

// A place in a file has 32 bits in ESP-IDF, and `struct folder` begins with this of its own.
struct vdir { int unused; };
#define ESP_VFS_FLAG_CONTEXT_PTR 1
#define ESP_VFS_FLAG_STATIC 2

typedef struct {
    int (*stat_p)(void *, const char *, struct stat *);
    int (*unlink_p)(void *, const char *);
    int (*rename_p)(void *, const char *, const char *);
    struct vdir *(*opendir_p)(void *, const char *);
    struct dirent *(*readdir_p)(void *, struct vdir *);
    int (*readdir_r_p)(void *, struct vdir *, struct dirent *, struct dirent **);
    long (*telldir_p)(void *, struct vdir *);
    void (*seekdir_p)(void *, struct vdir *, long);
    int (*closedir_p)(void *, struct vdir *);
    int (*mkdir_p)(void *, const char *, mode_t);
    int (*rmdir_p)(void *, const char *);
    int (*access_p)(void *, const char *, int);
    int (*ftruncate_p)(void *, int, int32_t);
} esp_vfs_dir_ops_t;

typedef struct {
    int (*open_p)(void *, const char *, int, int);
    int (*close_p)(void *, int);
    ssize_t (*read_p)(void *, int, void *, size_t);
    ssize_t (*write_p)(void *, int, const void *, size_t);
    ssize_t (*pread_p)(void *, int, void *, size_t, int32_t);
    ssize_t (*pwrite_p)(void *, int, const void *, size_t, int32_t);
    int32_t (*lseek_p)(void *, int, int32_t, int);
    int (*fsync_p)(void *, int);
    int (*fstat_p)(void *, int, struct stat *);
    int (*fcntl_p)(void *, int, int, int);
    const esp_vfs_dir_ops_t *dir;
} esp_vfs_fs_ops_t;

esp_err_t esp_vfs_register_fs(const char *at, const esp_vfs_fs_ops_t *ops, int flags, void *ctx);

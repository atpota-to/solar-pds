// The functions of a Unix C library that SQLite and Rust ask for by name and ESP-IDF does
// not have. Each does what is true here: one user, no links, no memory mapped from a file.

#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

void *mmap(void *at, size_t size, int protect, int flags, int fd, off_t offset)
{
    errno = ENOSYS;
    return (void *)-1;
}

int munmap(void *at, size_t size)
{
    errno = EINVAL;
    return -1;
}

long sysconf(int what)
{
    // The size of a page of memory, which SQLite measures the index of its log in.
    if (what == _SC_PAGESIZE) {
        return 4096;
    }
    errno = EINVAL;
    return -1;
}

int nanosleep(const struct timespec *wait, struct timespec *left)
{
    // At least as long as was asked for, in the scheduler's milliseconds, a day at a time:
    // the scheduler counts them in 32 bits, which 49 days fill. `pdMS_TO_TICKS` has the same
    // 32 bits for a thousand times as many, and is wrong after 71 minutes.
    const time_t day = 24 * 60 * 60;
    for (time_t rest = wait->tv_sec; rest > 0; rest -= day) {
        vTaskDelay((TickType_t)(rest < day ? rest : day) * configTICK_RATE_HZ);
    }
    vTaskDelay(pdMS_TO_TICKS((uint32_t)(wait->tv_nsec + 999999) / 1000000) + 1);
    return 0;
}

int lstat(const char *path, struct stat *st)
{
    return stat(path, st);
}

ssize_t readlink(const char *path, char *to, size_t size)
{
    // What a Unix says of a file that is there and is not a link.
    struct stat st;
    if (stat(path, &st) == 0) {
        errno = EINVAL;
    }
    return -1;
}

// Everything on the card is the program's own and nobody else's: see `files.c`.
int fchmod(int fd, mode_t mode)
{
    return 0;
}

int chmod(const char *path, mode_t mode)
{
    struct stat st;
    return stat(path, &st);
}

int fchown(int fd, uid_t owner, gid_t group)
{
    return 0;
}

uid_t geteuid(void)
{
    return 0;
}

int utimes(const char *path, const struct timeval times[2])
{
    return 0;
}

// Paths here are whole and there are no links, so all that is left is to say whether the
// file is there. A path with `.` or `..` in it is refused rather than given back as it is.
char *realpath(const char *path, char *to)
{
    struct stat st;
    if (path[0] != '/' || strstr(path, "/./") || strstr(path, "/..")) {
        errno = EINVAL;
        return NULL;
    }
    if (stat(path, &st) != 0) {
        return NULL;
    }
    size_t size = strlen(path) + 1;
    if (!to && !(to = malloc(size))) {
        return NULL;
    }
    return memcpy(to, path, size);
}

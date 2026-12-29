// What SQLite asks of `sys/mman.h`, which this C library does not have. Nothing can be
// mapped: `mmap` is in `main/gaps.c` and always fails. So is `lstat`, which SQLite looks for in
// `sys/stat.h`; it is declared here because SQLite reads this file and it need not be changed.
#pragma once

#include <sys/stat.h>
#include <sys/types.h>

#define PROT_READ 1
#define PROT_WRITE 2
#define MAP_SHARED 1
#define MAP_FAILED ((void *)-1)

void *mmap(void *at, size_t size, int protect, int flags, int fd, off_t offset);
int munmap(void *at, size_t size);

int lstat(const char *path, struct stat *st);

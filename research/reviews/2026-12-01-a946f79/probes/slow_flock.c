// LD_PRELOAD shim: a blocking flock(LOCK_EX), as take_in makes on its
// scratch file right after creating it, waits a second first. This only
// widens the window between File::create and File::lock in
// Store::take_in (crates/store/src/blob.rs); it changes no outcome that
// cannot already happen in a shorter window.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <sys/file.h>
#include <unistd.h>

int flock(int fd, int operation) {
    static int (*real)(int, int);
    if (!real) real = (int (*)(int, int))dlsym(RTLD_NEXT, "flock");
    if (operation == LOCK_EX) sleep(1);
    return real(fd, operation);
}

// Clocks that can be set, for one program: loaded before it with LD_PRELOAD,
// it adds what the file named in CLOCK_SHIM says, two 64-bit numbers of
// nanoseconds, to the wall clock and to the time since the start. x86-64 Linux
// with glibc only. Test use only.
#define _GNU_SOURCE
#include <time.h>
#include <stdint.h>
#include <stdlib.h>
#include <stdarg.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <linux/futex.h>
#include <dlfcn.h>
static volatile int64_t *off;
static int64_t none[2];
static long raw(long n, long a, long b, long c, long d, long e, long f) {
  register long r10 __asm__("r10") = d; register long r8 __asm__("r8") = e; register long r9 __asm__("r9") = f;
  long r; __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory"); return r;
}
static volatile int64_t *get(void) {
  if (!off) {
    const char *p = getenv("CLOCK_SHIM"); void *m = MAP_FAILED;
    if (p) { int fd = open(p, O_RDWR); if (fd >= 0) { m = mmap(0, 16, PROT_READ|PROT_WRITE, MAP_SHARED, fd, 0); close(fd); } }
    off = m == MAP_FAILED ? none : m;
  }
  return off;
}
static void add(struct timespec *t, int64_t ns) {
  int64_t s = t->tv_sec + ns / 1000000000, n = t->tv_nsec + ns % 1000000000;
  if (n >= 1000000000) { n -= 1000000000; s++; } if (n < 0) { n += 1000000000; s--; }
  t->tv_sec = s; t->tv_nsec = n;
}
int clock_gettime(clockid_t id, struct timespec *t) {
  long r = raw(SYS_clock_gettime, id, (long)t, 0, 0, 0, 0);
  if (r) return -1;
  if (id == CLOCK_REALTIME) add(t, get()[0]);
  if (id == CLOCK_MONOTONIC) add(t, get()[1]);
  return 0;
}
long syscall(long n, ...) {
  va_list v; va_start(v, n); long a[6]; for (int i = 0; i < 6; i++) a[i] = va_arg(v, long); va_end(v);
  struct timespec t;
  if (n == SYS_futex && (a[1] & FUTEX_CMD_MASK) == FUTEX_WAIT_BITSET && a[3] && !(a[1] & FUTEX_CLOCK_REALTIME)) {
    t = *(struct timespec *)a[3]; add(&t, -get()[1]); a[3] = (long)&t;
  }
  long r = raw(n, a[0], a[1], a[2], a[3], a[4], a[5]);
  if (r < 0 && r > -4096) { extern int *__errno_location(void); *__errno_location() = -r; return -1; }
  return r;
}

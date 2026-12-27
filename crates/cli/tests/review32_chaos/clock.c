/* Both clocks of a program, moved while it runs: for a test that has hours go
 * by between two requests, or that has a server whose clock was set wrong.
 *
 * CHAOS_CLOCK names a file of three numbers of eight bytes each:
 *
 *   0  how far ahead the time of day is, in milliseconds,
 *   1  how far ahead the clock is that nobody sets, in milliseconds,
 *   2  whether whoever waits until a time looks again now and then, for the
 *      clock may have been moved meanwhile. With 0 they sleep until then, and
 *      a program at rest is at rest.
 *
 * Rust waits until a time with the system call `futex`, by way of the C
 * library's `syscall`, and gives the time by the clock that nobody sets.
 * Test use only.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/futex.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#define SLICE_NS 15000000L

static const volatile int64_t *moved;

static long raw(long n, long a, long b, long c, long d, long e, long f) {
#if defined(__x86_64__)
  long out;
  register long r10 __asm__("r10") = d;
  register long r8 __asm__("r8") = e;
  register long r9 __asm__("r9") = f;
  __asm__ volatile("syscall" : "=a"(out)
                   : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9)
                   : "rcx", "r11", "memory");
#elif defined(__aarch64__)
  register long x8 __asm__("x8") = n;
  register long x0 __asm__("x0") = a;
  register long x1 __asm__("x1") = b;
  register long x2 __asm__("x2") = c;
  register long x3 __asm__("x3") = d;
  register long x4 __asm__("x4") = e;
  register long x5 __asm__("x5") = f;
  __asm__ volatile("svc 0" : "+r"(x0)
                   : "r"(x8), "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5)
                   : "memory");
  long out = x0;
#endif
  return out;
}

__attribute__((constructor)) static void begin(void) {
  const char *path = getenv("CHAOS_CLOCK");
  int file = path ? open(path, O_RDONLY | O_CLOEXEC) : -1;
  if (file < 0) return;
  void *at = mmap(NULL, 3 * sizeof *moved, PROT_READ, MAP_SHARED, file, 0);
  close(file);
  if (at != MAP_FAILED) moved = at;
}

static void add(struct timespec *to, int64_t ms) {
  int64_t ns = to->tv_nsec + (ms % 1000) * 1000000;
  to->tv_sec += ms / 1000 + (ns >= 1000000000) - (ns < 0);
  to->tv_nsec = ns >= 1000000000 ? ns - 1000000000 : ns < 0 ? ns + 1000000000 : ns;
}

int clock_gettime(clockid_t clock, struct timespec *out) {
  long failed = raw(SYS_clock_gettime, clock, (long)out, 0, 0, 0, 0);
  if (failed) {
    errno = (int)-failed;
    return -1;
  }
  if (moved && (clock == CLOCK_REALTIME || clock == CLOCK_REALTIME_COARSE)) add(out, moved[0]);
  if (moved && (clock == CLOCK_MONOTONIC || clock == CLOCK_MONOTONIC_COARSE || clock == CLOCK_BOOTTIME))
    add(out, moved[1]);
  return 0;
}

int gettimeofday(struct timeval *restrict out, void *restrict zone) {
  struct timespec now;
  (void)zone;
  clock_gettime(CLOCK_REALTIME, &now);
  out->tv_sec = now.tv_sec;
  out->tv_usec = now.tv_nsec / 1000;
  return 0;
}

time_t time(time_t *out) {
  struct timespec now;
  clock_gettime(CLOCK_REALTIME, &now);
  if (out) *out = now.tv_sec;
  return now.tv_sec;
}

/* Waits while *at is `is`, until a time by the moved clock. */
static long wait_until(long at, long op, long is, const struct timespec *until, long mask) {
  for (;;) {
    struct timespec now, real, to = *until;
    raw(SYS_clock_gettime, CLOCK_MONOTONIC, (long)&real, 0, 0, 0, 0);
    now = real;
    add(&now, moved[1]);
    if (now.tv_sec > to.tv_sec || (now.tv_sec == to.tv_sec && now.tv_nsec >= to.tv_nsec))
      return -ETIMEDOUT;
    add(&to, -moved[1]);
    int slices = moved[2] != 0;
    if (slices) {
      struct timespec soon = real;
      soon.tv_nsec += SLICE_NS;
      if (soon.tv_nsec >= 1000000000) soon.tv_sec++, soon.tv_nsec -= 1000000000;
      if (soon.tv_sec < to.tv_sec || (soon.tv_sec == to.tv_sec && soon.tv_nsec < to.tv_nsec)) to = soon;
      else slices = 0;
    }
    long out = raw(SYS_futex, at, op, is, (long)&to, 0, mask);
    if (out != -ETIMEDOUT) return out;
  }
}

long syscall(long n, ...) {
  va_list all;
  va_start(all, n);
  long a = va_arg(all, long), b = va_arg(all, long), c = va_arg(all, long);
  long d = va_arg(all, long), e = va_arg(all, long), f = va_arg(all, long);
  va_end(all);
  long out;
  if (moved && n == SYS_futex && d && (b & FUTEX_CMD_MASK) == FUTEX_WAIT_BITSET &&
      !(b & FUTEX_CLOCK_REALTIME))
    out = wait_until(a, b, c, (const struct timespec *)d, f);
  else
    out = raw(n, a, b, c, d, e, f);
  if (out < 0 && out > -4096) {
    errno = (int)-out;
    return -1;
  }
  return out;
}

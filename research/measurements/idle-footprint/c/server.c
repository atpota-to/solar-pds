// Minimal single-threaded epoll HTTP/1.1 server + SQLite amalgamation.
// GET /health runs one prepared statement. Blocks in epoll_wait(-1) when idle.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/epoll.h>
#include <sys/socket.h>
#include <unistd.h>
#include <arpa/inet.h>
#include "sqlite3.h"

#define MAXFD 4096
#define BUFSZ 4096
struct conn { int used; size_t len; char buf[BUFSZ]; };
static struct conn *conns[MAXFD];
static sqlite3_stmt *stmt;

static void closefd(int ep, int fd) {
    epoll_ctl(ep, EPOLL_CTL_DEL, fd, NULL);
    close(fd);
    free(conns[fd]);
    conns[fd] = NULL;
}

static int respond(int fd, const char *head, size_t n) {
    char body[64], out[256];
    const char *status = "404 Not Found";
    int blen = snprintf(body, sizeof body, "not found\n");
    if (n >= 12 && !memcmp(head, "GET /health ", 12)) {
        sqlite3_reset(stmt);
        long long rows = sqlite3_step(stmt) == SQLITE_ROW ? sqlite3_column_int64(stmt, 0) : -1;
        blen = snprintf(body, sizeof body, "{\"ok\":true,\"rows\":%lld}\n", rows);
        status = "200 OK";
    }
    int close_it = memmem(head, n, "onnection: close", 16) != NULL;
    int olen = snprintf(out, sizeof out,
        "HTTP/1.1 %s\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: %s\r\n\r\n%s",
        status, blen, close_it ? "close" : "keep-alive", body);
    if (write(fd, out, olen) != olen) return 1;
    return close_it;
}

int main(void) {
    signal(SIGPIPE, SIG_IGN);
    const char *dbpath = getenv("DB") ? getenv("DB") : "bench.db";
    int port = getenv("PORT") ? atoi(getenv("PORT")) : 8080;
    sqlite3 *db;
    if (sqlite3_open(dbpath, &db) != SQLITE_OK) { fprintf(stderr, "open failed\n"); return 1; }
    char *err = NULL;
    if (sqlite3_exec(db,
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;"
            "CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v BLOB);"
            "INSERT OR IGNORE INTO kv VALUES ('hello', x'00');", NULL, NULL, &err) != SQLITE_OK) {
        fprintf(stderr, "init: %s\n", err); return 1;
    }
    sqlite3_prepare_v2(db, "SELECT count(*) FROM kv", -1, &stmt, NULL);

    int ls = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0), one = 1;
    setsockopt(ls, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
    struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
    if (bind(ls, (struct sockaddr *)&a, sizeof a) || listen(ls, 128)) { perror("bind/listen"); return 1; }
    int ep = epoll_create1(EPOLL_CLOEXEC);
    struct epoll_event ev = { .events = EPOLLIN, .data.fd = ls }, evs[64];
    epoll_ctl(ep, EPOLL_CTL_ADD, ls, &ev);

    for (;;) {
        int n = epoll_wait(ep, evs, 64, -1);
        for (int i = 0; i < n; i++) {
            int fd = evs[i].data.fd;
            if (fd == ls) {
                for (;;) {
                    int c = accept4(ls, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
                    if (c < 0) break;
                    if (c >= MAXFD || !(conns[c] = calloc(1, sizeof(struct conn)))) { close(c); continue; }
                    setsockopt(c, IPPROTO_TCP, TCP_NODELAY, &one, sizeof one);
                    ev.events = EPOLLIN; ev.data.fd = c;
                    epoll_ctl(ep, EPOLL_CTL_ADD, c, &ev);
                }
                continue;
            }
            struct conn *c = conns[fd];
            if (!c) continue;
            ssize_t r = read(fd, c->buf + c->len, BUFSZ - c->len);
            if (r == 0 || (r < 0 && errno != EAGAIN)) { closefd(ep, fd); continue; }
            if (r < 0) continue;
            c->len += r;
            for (;;) {
                char *end = memmem(c->buf, c->len, "\r\n\r\n", 4);
                if (!end) { if (c->len == BUFSZ) closefd(ep, fd); break; }
                size_t hl = end + 4 - c->buf;
                if (respond(fd, c->buf, hl)) { closefd(ep, fd); break; }
                memmove(c->buf, c->buf + hl, c->len - hl);
                c->len -= hl;
            }
        }
    }
}

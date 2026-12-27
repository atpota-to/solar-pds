/* slowsync MICROSECONDS CMD ARGS... : runs CMD with every fsync and fdatasync, of any thread and any
   child, made that much slower, and nothing else. The kernel hands those two calls to a watcher
   (seccomp's user notification), which sleeps and then lets them go on as they were. No other call
   stops anywhere, which is what ptrace cannot do: strace -f, also with --seccomp-bpf, stops a new
   thread at every call until that thread has met one of those traced.
   The watcher is nobody's child here (init's), so it is not counted with CMD, whose pid is ours.
   gcc -O2 -pthread -o slowsync slowsync.c */
#define _GNU_SOURCE
#include <errno.h>
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <poll.h>
#include <pthread.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/prctl.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int notices;
static long micros;

static void die(const char *what) { perror(what); _exit(127); }

static void *one(void *id) {
	struct timespec t = {micros / 1000000, micros % 1000000 * 1000};
	nanosleep(&t, NULL);
	struct seccomp_notif_resp r = {.id = (__u64)(size_t)id, .flags = SECCOMP_USER_NOTIF_FLAG_CONTINUE};
	ioctl(notices, SECCOMP_IOCTL_NOTIF_SEND, &r); /* ENOENT if the caller has gone */
	return NULL;
}

static void watch(void) {
	pthread_attr_t small;
	pthread_attr_init(&small);
	pthread_attr_setdetachstate(&small, PTHREAD_CREATE_DETACHED);
	pthread_attr_setstacksize(&small, 64 * 1024);
	for (;;) {
		struct seccomp_notif n;
		struct pollfd p = {notices, POLLIN, 0};
		if (poll(&p, 1, -1) > 0 && !(p.revents & POLLIN)) _exit(0); /* nobody is left */
		memset(&n, 0, sizeof n);
		if (ioctl(notices, SECCOMP_IOCTL_NOTIF_RECV, &n)) {
			if (errno == EINTR || errno == ENOENT) continue; /* killed while it asked */
			_exit(0);
		}
		pthread_t t;
		if (pthread_create(&t, &small, one, (void *)(size_t)n.id)) one((void *)(size_t)n.id);
	}
}

int main(int argc, char **argv) {
	if (argc < 3) return 2;
	micros = atol(argv[1]);
	int pair[2];
	if (socketpair(AF_UNIX, SOCK_STREAM, 0, pair)) die("socketpair");
	pid_t first = fork();
	if (first < 0) die("fork");
	char byte = 0, room[CMSG_SPACE(sizeof(int))];
	struct iovec v = {&byte, 1};
	struct msghdr m = {.msg_iov = &v, .msg_iovlen = 1, .msg_control = room, .msg_controllen = sizeof room};
	if (first == 0) {
		if (fork()) _exit(0);
		setsid();
		close(pair[1]);
		if (recvmsg(pair[0], &m, 0) != 1 || !CMSG_FIRSTHDR(&m)) _exit(1);
		memcpy(&notices, CMSG_DATA(CMSG_FIRSTHDR(&m)), sizeof(int));
		close(pair[0]);
		watch();
	}
	waitpid(first, NULL, 0);
	close(pair[0]);
	struct sock_filter f[] = {
		BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
		BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, __NR_fsync, 1, 0),
		BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, __NR_fdatasync, 0, 1),
		BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_USER_NOTIF),
		BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
	};
	struct sock_fprog p = {sizeof f / sizeof *f, f};
	if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)) die("no_new_privs");
	int fd = syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, SECCOMP_FILTER_FLAG_NEW_LISTENER, &p);
	if (fd < 0) die("seccomp");
	m.msg_controllen = CMSG_SPACE(sizeof(int));
	struct cmsghdr *c = CMSG_FIRSTHDR(&m);
	c->cmsg_level = SOL_SOCKET, c->cmsg_type = SCM_RIGHTS, c->cmsg_len = CMSG_LEN(sizeof(int));
	memcpy(CMSG_DATA(c), &fd, sizeof(int));
	if (sendmsg(pair[1], &m, 0) != 1) die("sendmsg");
	close(fd), close(pair[1]);
	execvp(argv[2], argv + 2);
	die(argv[2]);
}

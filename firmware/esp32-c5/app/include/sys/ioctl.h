// What SQLite asks of `sys/ioctl.h`: the function, which it only calls on a kind of file
// system that is not here.
#pragma once

int ioctl(int fd, int request, ...);

"""Brings up the loopback of the network that netns.sh made."""
import fcntl, socket, struct
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
fcntl.ioctl(s, 0x8914, struct.pack("16sH14x", b"lo", 0x49))
# A second address, from the range kept for carriers (100.64.0.0/10), which nobody on the internet has. Some servers
# connect to no address that their language calls private, and Python does not call this one that.
fcntl.ioctl(s, 0x8916, struct.pack("16sHH4s8x", b"lo:1", socket.AF_INET, 0, socket.inet_aton("100.64.0.1")))

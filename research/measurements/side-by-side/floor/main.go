// A server whose cost and delay are known. Path or method do not matter, flags do.
package main

import (
	"bufio"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"runtime"
	"strings"
	"sync/atomic"
	"syscall"
	"time"
	"unsafe"
)

var spin = flag.Int("spin", 0, "us of processor time for each request")
var sleep = flag.Int("sleep", 0, "us of waiting for each")
var every = flag.Int("every", 0, "every n-th")
var slow = flag.Int("slow", 0, "us more")
var body = flag.Int("body", 100, "")
var mode = flag.String("mode", "length", "length, chunked, close")
var child = flag.Int("child", 0, "after so many requests a child does the work")
var worker = flag.Bool("worker", false, "")
var wait = flag.Int("wait", 0, "us before it listens")
var addr = flag.String("addr", "127.0.0.1:2583", "")

func cpu(id uintptr) int64 {
	var t syscall.Timespec
	syscall.Syscall(syscall.SYS_CLOCK_GETTIME, id, uintptr(unsafe.Pointer(&t)), 0)
	return t.Nano()
}
func burn(us int) {
	if us == 0 {
		return
	}
	e := cpu(3) + int64(us)*1000
	for cpu(3) < e {
	}
}
func main() {
	flag.Parse()
	if *worker {
		runtime.LockOSThread()
		r := bufio.NewReader(os.Stdin)
		for {
			if _, e := r.ReadByte(); e != nil {
				return
			}
			burn(*spin)
			os.Stdout.Write([]byte{1})
		}
	}
	time.Sleep(time.Duration(*wait) * time.Microsecond)
	l, e := net.Listen("tcp", *addr)
	if e != nil {
		panic(e)
	}
	b := []byte(strings.Repeat("x", *body))
	var n int64
	for {
		c, e := l.Accept()
		if e != nil {
			return
		}
		go func() {
			runtime.LockOSThread()
			defer c.Close()
			r := bufio.NewReader(c)
			var in io.Writer
			var out *bufio.Reader
			for {
				q, e := http.ReadRequest(r)
				if e != nil {
					return
				}
				io.Copy(io.Discard, q.Body)
				k := atomic.AddInt64(&n, 1)
				if *child > 0 && k > int64(*child) {
					if in == nil {
						x := exec.Command(os.Args[0], "-worker", "-spin", fmt.Sprint(*spin))
						in, _ = x.StdinPipe()
						o, _ := x.StdoutPipe()
						out = bufio.NewReader(o)
						x.Start()
					}
					in.Write([]byte{1})
					out.ReadByte()
				} else {
					burn(*spin)
				}
				if *sleep > 0 {
					time.Sleep(time.Duration(*sleep) * time.Microsecond)
				}
				if *every > 0 && k%int64(*every) == 0 {
					time.Sleep(time.Duration(*slow) * time.Microsecond)
				}
				switch *mode {
				case "chunked":
					fmt.Fprintf(c, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
					for at := 0; at < len(b); at += 4000 {
						p := b[at:min(at+4000, len(b))]
						fmt.Fprintf(c, "%x\r\n%s\r\n", len(p), p)
					}
					fmt.Fprint(c, "0\r\n\r\n")
				case "close":
					fmt.Fprintf(c, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: %d\r\n\r\n%s", len(b), b)
					return
				default:
					c.Write(append([]byte(fmt.Sprintf("HTTP/1.1 200 OK\r\nContent-Length: %d\r\n\r\n", len(b))), b...))
				}
			}
		}()
	}
}

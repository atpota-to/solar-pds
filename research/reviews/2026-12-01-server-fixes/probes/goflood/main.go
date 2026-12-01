// A fast flood of silent connections, each displacing the one that has
// waited longest, while one client connects and asks at once, over and over.
//
// usage: goflood ADDR SECONDS FLOODERS
package main

import (
	"bufio"
	"fmt"
	"net"
	"os"
	"strconv"
	"sync"
	"sync/atomic"
	"time"
)

func main() {
	addr := os.Args[1]
	secs, _ := strconv.Atoi(os.Args[2])
	flooders, _ := strconv.Atoi(os.Args[3])
	var opened int64
	stop := make(chan struct{})
	var wg sync.WaitGroup
	for i := 0; i < flooders; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			held := make([]net.Conn, 0, 256)
			for {
				select {
				case <-stop:
					for _, c := range held {
						c.Close()
					}
					return
				default:
				}
				c, err := net.Dial("tcp", addr)
				if err != nil {
					continue
				}
				atomic.AddInt64(&opened, 1)
				held = append(held, c)
				if len(held) >= 200 {
					held[0].Close()
					held = held[1:]
				}
			}
		}()
	}
	time.Sleep(time.Second)
	results := map[string]int{}
	end := time.Now().Add(time.Duration(secs) * time.Second)
	for time.Now().Before(end) {
		c, err := net.Dial("tcp", addr)
		if err != nil {
			results["dial: "+err.Error()]++
			continue
		}
		c.SetDeadline(time.Now().Add(5 * time.Second))
		fmt.Fprintf(c, "GET /xrpc/_health HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n")
		line, err := bufio.NewReader(c).ReadString('\n')
		if line == "" {
			if err != nil {
				line = "no answer: " + err.Error()
			}
		}
		if len(line) > 40 {
			line = line[:40]
		}
		results[line]++
		c.Close()
		time.Sleep(5 * time.Millisecond)
	}
	close(stop)
	wg.Wait()
	fmt.Printf("%d flooders opened %d silent connections in %ds (%d/s)\n", flooders, opened, secs+1, opened/int64(secs+1))
	for k, v := range results {
		fmt.Printf("  %5d x %q\n", v, k)
	}
}

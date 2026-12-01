// Sends each corpus case through Go's httputil.ReverseProxy (the same
// net/http server + Transport pairing that cloudflared and Caddy are built
// on) and records the exact bytes the proxy writes to its upstream.
package main

import (
	"bufio"
	"bytes"
	"encoding/hex"
	"fmt"
		"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"strings"
	"sync"
	"time"
)

func main() {
	in, _ := os.Open(os.Args[1])
	defer in.Close()
	outf, _ := os.Create(os.Args[2])
	defer outf.Close()
	w := bufio.NewWriter(outf)
	defer w.Flush()

	// The upstream tap: records everything one connection sends until it has
	// been quiet for a moment, then answers and closes.
	var mu sync.Mutex
	var captures [][]byte
	var wg sync.WaitGroup
	tap, _ := net.Listen("tcp", "127.0.0.1:0")
	go func() {
		for {
			c, err := tap.Accept()
			if err != nil {
				return
			}
			wg.Add(1)
			go func(c net.Conn) {
				defer wg.Done()
				defer c.Close()
				var got []byte
				buf := make([]byte, 65536)
				answered := false
				for {
					c.SetReadDeadline(time.Now().Add(150 * time.Millisecond))
					n, err := c.Read(buf)
					got = append(got, buf[:n]...)
					if !answered && bytes.Contains(got, []byte("\r\n\r\n")) {
						// Let any body arrive before answering.
						c.SetReadDeadline(time.Now().Add(30 * time.Millisecond))
						for {
							n, err := c.Read(buf)
							got = append(got, buf[:n]...)
							if err != nil {
								break
							}
						}
						c.Write([]byte("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"))
						answered = true
						break
					}
					if err != nil {
						break
					}
				}
				mu.Lock()
				captures = append(captures, got)
				mu.Unlock()
			}(c)
		}
	}()

	target, _ := url.Parse("http://" + tap.Addr().String())
	proxy := httputil.NewSingleHostReverseProxy(target)
	proxy.Transport = &http.Transport{DisableKeepAlives: true}
	proxy.ErrorLog = nil
	pl, _ := net.Listen("tcp", "127.0.0.1:0")
	srv := &http.Server{Handler: proxy, ReadTimeout: 2 * time.Second}
	go srv.Serve(pl)

	sc := bufio.NewScanner(in)
	sc.Buffer(make([]byte, 1<<20), 1<<20)
	idx := 0
	for sc.Scan() {
		data, _ := hex.DecodeString(strings.TrimSpace(sc.Text()))
		c, err := net.Dial("tcp", pl.Addr().String())
		if err != nil {
			panic(err)
		}
		c.Write(data)
		// No half-close: Go's server would take it as the client going
		// away and abandon the upstream request. Read until quiet.
		rb := make([]byte, 65536)
		for {
			c.SetReadDeadline(time.Now().Add(400 * time.Millisecond))
			_, err := c.Read(rb)
			if err != nil {
				break
			}
		}
		c.Close()
		wg.Wait()
		mu.Lock()
		for _, cap := range captures {
			fmt.Fprintf(w, "%d\t%s\n", idx, hex.EncodeToString(cap))
		}
		captures = nil
		mu.Unlock()
		idx++
	}
}

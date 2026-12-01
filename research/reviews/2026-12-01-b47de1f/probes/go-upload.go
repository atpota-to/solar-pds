package main

import (
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"time"
)

type slow struct{ left int }

func (s *slow) Read(p []byte) (int, error) {
	if s.left == 0 {
		return 0, io.EOF
	}
	time.Sleep(25 * time.Millisecond)
	n := 64 * 1024
	if n > len(p) {
		n = len(p)
	}
	for i := 0; i < n; i++ {
		p[i] = 0x55
	}
	s.left--
	return n, nil
}

func main() {
	addr, token, mode, crowd := os.Args[1], os.Args[2], os.Args[3], os.Args[4] == "crowd"
	target := "http://" + addr
	if mode == "proxy" {
		u, _ := url.Parse(target)
		rp := httputil.NewSingleHostReverseProxy(u)
		ln, _ := net.Listen("tcp", "127.0.0.1:0")
		go http.Serve(ln, rp)
		target = "http://" + ln.Addr().String()
	}
	if crowd {
		go func() {
			time.Sleep(300 * time.Millisecond)
			var held []net.Conn
			for i := 0; i < 65; i++ {
				c, err := net.Dial("tcp", addr)
				if err == nil {
					held = append(held, c)
				}
			}
			time.Sleep(10 * time.Second)
			_ = held
		}()
	}
	body := &slow{left: 60}
	req, _ := http.NewRequest("POST", target+"/xrpc/com.atproto.repo.uploadBlob", body)
	req.ContentLength = 60 * 64 * 1024
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("Content-Type", "image/jpeg")
	began := time.Now()
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		fmt.Printf("%s crowd=%v: error after %v: %v\n", mode, crowd, time.Since(began), err)
		return
	}
	b, _ := io.ReadAll(resp.Body)
	fmt.Printf("%s crowd=%v: %d %s after %v\n", mode, crowd, resp.StatusCode, b, time.Since(began))
}

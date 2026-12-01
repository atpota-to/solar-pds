// Runs Go's net/http server over the corpus: one connection per case.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"strings"
	"sync"
	"time"
)

type seen struct {
	method, uri, proto string
	close              bool
	te                 string
	cl                 int64
	body               int
	bodyErr            string
}

func main() {
	in, _ := os.Open(os.Args[1])
	defer in.Close()
	outf, _ := os.Create(os.Args[2])
	defer outf.Close()
	w := bufio.NewWriter(outf)
	defer w.Flush()

	var mu sync.Mutex
	records := map[string][]seen{}
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		panic(err)
	}
	srv := &http.Server{
		ReadTimeout: 2 * time.Second,
		Handler: http.HandlerFunc(func(rw http.ResponseWriter, r *http.Request) {
			b, err := io.ReadAll(r.Body)
			s := seen{method: r.Method, uri: r.RequestURI, proto: r.Proto, close: r.Close, te: strings.Join(r.TransferEncoding, ","), cl: r.ContentLength, body: len(b)}
			if err != nil {
				s.bodyErr = err.Error()
			}
			mu.Lock()
			records[r.RemoteAddr] = append(records[r.RemoteAddr], s)
			mu.Unlock()
			rw.Header().Set("Content-Length", "0")
			rw.WriteHeader(200)
		}),
	}
	go srv.Serve(ln)
	sc := bufio.NewScanner(in)
	sc.Buffer(make([]byte, 1<<20), 1<<20)
	for sc.Scan() {
		data, _ := hex.DecodeString(strings.TrimSpace(sc.Text()))
		c, err := net.Dial("tcp", ln.Addr().String())
		if err != nil {
			panic(err)
		}
		local := c.LocalAddr().String()
		c.Write(data)
		c.(*net.TCPConn).CloseWrite()
		c.SetReadDeadline(time.Now().Add(3 * time.Second))
		resp, _ := io.ReadAll(c)
		c.Close()
		// The handler has finished by the time the connection is closed by
		// the server, which is what ReadAll waited for.
		mu.Lock()
		rs := records[local]
		delete(records, local)
		mu.Unlock()
		status := ""
		if len(resp) >= 12 {
			status = string(resp[9:12])
		}
		if len(rs) == 0 {
			fmt.Fprintf(w, "err\t%s\n", status)
			continue
		}
		f := rs[0]
		marker := "nomarker"
		for _, r := range rs {
			if r.uri == "/MARKER" {
				marker = "marker"
			}
		}
		framing := "none"
		if f.te != "" || f.cl != 0 || f.body != 0 {
			framing = fmt.Sprintf("te=%s,cl=%d,body=%d", f.te, f.cl, f.body)
		}
		ka := "ka"
		if f.close {
			ka = "close"
		}
		fmt.Fprintf(w, "ok\t%s\t%q\t%s\t%s\t%s\t%s\t%s\n", f.method, f.uri, strings.TrimPrefix(f.proto, "HTTP/"), ka, framing, marker, f.bodyErr)
	}
}

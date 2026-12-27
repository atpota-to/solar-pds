// pdsload asks an atproto PDS for one thing over and over and says how long it took and what
// the server spent on it. Each worker has a connection of its own that it keeps, sends a
// request, reads the whole answer and only then sends the next. It speaks HTTP/1.1 on plain
// sockets, so that it takes little of the machine it shares with the server.
package main

import (
	"bufio"
	"bytes"
	"crypto/rand"
	"encoding/base64"
	"encoding/binary"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	mrand "math/rand/v2"
	"net"
	"os"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

type person struct{ Did, Handle, Token string }
type key struct{ C, R string }
type input struct {
	People []person
	Keys   []key  // records of the first person
	Blob   string // a blob of the first person
}

const host = "pds.bench.test"

var (
	addr   = flag.String("addr", "127.0.0.1:2583", "")
	op     = flag.String("op", "getRecord", "")
	conc   = flag.Int("c", 1, "workers")
	count  = flag.Int("n", 0, "how many in all; 0 for as long as -d says")
	dur    = flag.Duration("d", 4*time.Second, "")
	warm   = flag.Int("warm", 0, "requests of each worker that are not counted")
	in     = flag.String("in", "", "the people and keys, as JSON")
	spread = flag.Bool("spread", false, "each worker writes as a person of its own, from the second on")
	seed   = flag.Uint64("seed", 1, "")
	from   = flag.Int("from", 0, "number of the first post written")
	pids   = flag.String("pids", "", "processes of the server")
	size   = flag.Int("size", 1000000, "bytes of an upload")
	rate   = flag.Float64("rate", 0, "requests a second, each sent when it is due whether or not those before were answered; 0 for one after the other")
	beside = flag.Float64("beside", 0, "posts a second that the second person writes meanwhile, on a connection of its own; below 0 for as many as are answered")
	zip    = flag.Bool("gzip", false, "say that a compressed answer is welcome, as browsers, relays and Go's client do")
	fresh  = flag.Bool("fresh", false, "a new connection for every request")
	view   = flag.String("appview", "", "address to stand in for the AppView at, for -op proxied")
	hello  = flag.Duration("hello", 0, "what a new connection to the AppView takes before its first request is read")
	think  = flag.Duration("think", 0, "what the AppView takes to answer")
	most   = flag.Duration("most", 15*time.Second, "no request of -n is begun after this")
	pause  = flag.Duration("pause", 0, "what each worker waits before a request")
	least  = flag.Int64("least", 0, "an answer of 200 with a shorter body is not a right one, and counts as 299")
	usageF = flag.String("cpu", "", "cpuacct.usage of the group of processes that the server is in, for -pids that come and go")
)

type client struct {
	c net.Conn
	r *bufio.Reader
	w []byte

	used bool
	why  bytes.Buffer // what an answer other than 200 said
}

func dial() *client {
	c, err := net.Dial("tcp", *addr)
	if err != nil {
		fmt.Fprintln(os.Stderr, "dial:", err)
		os.Exit(3)
	}
	return &client{c: c, r: bufio.NewReaderSize(c, 1<<16)}
}

// do sends what is in w and reads the answer: its status, and how long its body was.
func (k *client) do(req []byte, keep *bytes.Buffer) (int, int64, error) {
	if *fresh && k.used {
		n := dial()
		k.c, k.r = n.c, n.r
	}
	k.used = true
	k.c.SetDeadline(time.Now().Add(180 * time.Second))
	if _, err := k.c.Write(req); err != nil {
		return 0, 0, err
	}
	line, err := k.r.ReadSlice('\n')
	if err != nil {
		return 0, 0, err
	}
	if len(line) < 12 {
		return 0, 0, fmt.Errorf("short status line %q", line)
	}
	status, _ := strconv.Atoi(string(line[9:12]))
	length, chunked, closes := int64(-1), false, false
	for {
		line, err = k.r.ReadSlice('\n')
		if err != nil {
			return 0, 0, err
		}
		if len(line) <= 2 {
			break
		}
		at := bytes.IndexByte(line, ':')
		if at < 0 {
			continue
		}
		name, value := line[:at], bytes.TrimSpace(line[at+1:])
		switch {
		case bytes.EqualFold(name, []byte("content-length")):
			length, _ = strconv.ParseInt(string(value), 10, 64)
		case bytes.EqualFold(name, []byte("transfer-encoding")):
			chunked = bytes.Contains(bytes.ToLower(value), []byte("chunked"))
		case bytes.EqualFold(name, []byte("connection")):
			closes = bytes.EqualFold(value, []byte("close"))
		}
	}
	var to io.Writer = io.Discard
	if keep != nil {
		to = keep
	}
	if status != 200 {
		k.why.Reset()
		to = &k.why
	}
	var got int64
	switch {
	case chunked:
		for {
			line, err = k.r.ReadSlice('\n')
			if err != nil {
				return 0, 0, err
			}
			hex := strings.TrimSpace(strings.SplitN(string(line), ";", 2)[0])
			n, err := strconv.ParseInt(hex, 16, 64)
			if err != nil {
				return 0, 0, err
			}
			if n == 0 {
				for {
					line, err = k.r.ReadSlice('\n')
					if err != nil {
						return 0, 0, err
					}
					if len(line) <= 2 {
						break
					}
				}
				break
			}
			m, err := io.CopyN(to, k.r, n)
			got += m
			if err != nil {
				return 0, 0, err
			}
			k.r.Discard(2)
		}
	case length >= 0:
		got, err = io.CopyN(to, k.r, length)
		if err != nil {
			return 0, 0, err
		}
	case status != 204 && status != 304:
		got, err = io.Copy(to, k.r)
		closes = true
		if err != nil {
			return 0, 0, err
		}
	}
	if *fresh {
		k.c.Close()
	} else if closes {
		k.c.Close()
		n := dial()
		k.c, k.r = n.c, n.r
		atomic.AddInt64(&reopened, 1)
	}
	return status, got, nil
}

var reopened int64

func get(path, token string) []byte {
	auth := ""
	if token != "" {
		auth = "Authorization: Bearer " + token + "\r\n"
	}
	if *zip {
		auth += "Accept-Encoding: gzip\r\n"
	}
	if *fresh {
		auth += "Connection: close\r\n"
	}
	return []byte("GET " + path + " HTTP/1.1\r\nHost: " + host + "\r\n" + auth + "Accept: */*\r\n\r\n")
}

func send(path, token, ctype string, body []byte) []byte {
	head := "POST " + path + " HTTP/1.1\r\nHost: " + host + "\r\nAuthorization: Bearer " + token +
		"\r\nContent-Type: " + ctype + "\r\nContent-Length: " + strconv.Itoa(len(body)) + "\r\n\r\n"
	return append([]byte(head), body...)
}

var words = strings.Fields("the sun was out all day and the battery is full again so the little server stays awake tonight")

func post(n int) string {
	var s []string
	for i := 0; i < 8+n%23; i++ {
		s = append(s, words[(n*7+i*3)%len(words)])
	}
	t := time.Unix(int64(1_790_000_000+n*37), 0).UTC().Format("2006-01-02T15:04:05.000Z")
	return fmt.Sprintf(`{"$type":"app.bsky.feed.post","text":"%s %d","langs":["en"],"createdAt":"%s"}`, strings.Join(s, " "), n, t)
}

// ask gives what makes one request after another for a worker.
func ask(d *input, worker int) func(i int) []byte {
	r := mrand.New(mrand.NewPCG(*seed, uint64(worker)))
	p := d.People[0]
	if *spread {
		p = d.People[1+worker%(len(d.People)-1)]
	}
	switch *op {
	case "health":
		q := get("/xrpc/_health", "")
		return func(int) []byte { return q }
	case "getRecord", "proof":
		name := "com.atproto.repo.getRecord?repo="
		if *op == "proof" {
			name = "com.atproto.sync.getRecord?did="
		}
		return func(int) []byte {
			k := d.Keys[r.IntN(len(d.Keys))]
			return get("/xrpc/"+name+p.Did+"&collection="+k.C+"&rkey="+k.R, "")
		}
	case "listRecords": // a page of 100 posts from a place in the collection drawn at random
		var posts []string
		for _, k := range d.Keys {
			if k.C == "app.bsky.feed.post" {
				posts = append(posts, k.R)
			}
		}
		sort.Strings(posts)
		return func(int) []byte {
			at := 200 + r.IntN(len(posts)-200)
			return get("/xrpc/com.atproto.repo.listRecords?repo="+p.Did+"&collection=app.bsky.feed.post&limit=100&cursor="+posts[at], "")
		}
	case "firstPage":
		q := get("/xrpc/com.atproto.repo.listRecords?repo="+p.Did+"&collection=app.bsky.feed.post&limit=100", "")
		return func(int) []byte { return q }
	case "getRepo":
		q := get("/xrpc/com.atproto.sync.getRepo?did="+p.Did, "")
		return func(int) []byte { return q }
	case "getSession":
		q := get("/xrpc/com.atproto.server.getSession", p.Token)
		return func(int) []byte { return q }
	case "proxied": // what the app asks for when it is opened
		q := get("/xrpc/app.bsky.feed.getTimeline?limit=50", p.Token)
		return func(int) []byte { return q }
	case "getBlob":
		q := get("/xrpc/com.atproto.sync.getBlob?did="+p.Did+"&cid="+d.Blob, "")
		return func(int) []byte { return q }
	case "uploadBlob":
		b := make([]byte, *size)
		rand.Read(b)
		copy(b, "\x89PNG\r\n\x1a\n")
		return func(i int) []byte { // each one different
			binary.BigEndian.PutUint64(b[100:], uint64(i)<<16|uint64(worker))
			return send("/xrpc/com.atproto.repo.uploadBlob", p.Token, "image/png", b)
		}
	case "createRecord":
		return func(i int) []byte {
			body := fmt.Sprintf(`{"repo":"%s","collection":"app.bsky.feed.post","record":%s}`, p.Did, post(*from+i*(*conc)+worker))
			return send("/xrpc/com.atproto.repo.createRecord", p.Token, "application/json", []byte(body))
		}
	}
	fmt.Fprintln(os.Stderr, "no such op")
	os.Exit(2)
	return nil
}

var hellos int64

// standIn is an AppView: 30 KB of JSON for whatever it is asked. It speaks plain HTTP, so the
// time that a handshake takes over the internet is slept away once for each new connection.
func standIn() {
	l, err := net.Listen("tcp", *view)
	if err != nil {
		panic(err)
	}
	body := []byte(`{"feed":["` + strings.Repeat("the sun was out ", 1900) + `"]}`)
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			go func() {
				defer c.Close()
				r := bufio.NewReaderSize(c, 1<<14)
				if _, err := r.Peek(1); err != nil { // opened and not used
					return
				}
				atomic.AddInt64(&hellos, 1)
				time.Sleep(*hello)
				for {
					closes := false
					for {
						l, err := r.ReadString('\n')
						if err != nil {
							return
						}
						if l = strings.ToLower(strings.TrimSpace(l)); l == "" {
							break
						}
						closes = closes || l == "connection: close"
					}
					time.Sleep(*think)
					fmt.Fprintf(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\n\r\n%s", len(body), body)
					if closes {
						return
					}
				}
			}()
		}
	}()
}

// writer has the second person post until it is told to stop, and says how long each took.
func writer(d *input, stop chan struct{}) (took []float64, refused int) {
	p, k := d.People[min(1, len(d.People)-1)], dial()
	began := time.Now()
	for i := 0; ; i++ {
		t := time.Now()
		if *beside > 0 {
			due := began.Add(time.Duration(float64(i) / *beside * 1e9))
			if wait := time.Until(due); wait > 0 {
				select {
				case <-stop:
					return
				case <-time.After(wait):
				}
				t = time.Now()
			} else {
				t = due
			}
		}
		select {
		case <-stop:
			return
		default:
		}
		body := fmt.Sprintf(`{"repo":"%s","collection":"app.bsky.feed.post","record":%s}`, p.Did, post(*from+i))
		s, _, err := k.do(send("/xrpc/com.atproto.repo.createRecord", p.Token, "application/json", []byte(body)), nil)
		if err != nil || s != 200 {
			if refused++; refused > 20 {
				return
			}
			if err != nil {
				k = dial()
			}
			continue
		}
		took = append(took, float64(time.Since(t).Nanoseconds())/1e6)
	}
}

type spent struct{ cpu, written, wchar float64 }

func usage() (u spent) {
	for _, pid := range strings.Split(*pids, ",") {
		if pid == "" {
			continue
		}
		b, _ := os.ReadFile("/proc/" + pid + "/stat")
		if at := bytes.LastIndexByte(b, ')'); at > 0 {
			f := strings.Fields(string(b[at+1:]))
			a, _ := strconv.ParseFloat(f[11], 64)
			s, _ := strconv.ParseFloat(f[12], 64)
			u.cpu += (a + s) * 10 // milliseconds, with 100 ticks a second
		}
		b, _ = os.ReadFile("/proc/" + pid + "/io")
		for _, l := range strings.Split(string(b), "\n") {
			var v float64
			if n, _ := fmt.Sscanf(l, "write_bytes: %f", &v); n == 1 {
				u.written += v
			}
			if n, _ := fmt.Sscanf(l, "wchar: %f", &v); n == 1 {
				u.wchar += v
			}
		}
	}
	if b, err := os.ReadFile(*usageF); err == nil {
		// The first kind of cgroup has a file with one number, nanoseconds. The second has
		// cpu.stat, whose first line is usage_usec.
		if f := strings.Fields(string(b)); len(f) == 1 {
			ns, _ := strconv.ParseFloat(f[0], 64)
			u.cpu = ns / 1e6
		} else if len(f) > 1 {
			us, _ := strconv.ParseFloat(f[1], 64)
			u.cpu = us / 1e3
		}
	}
	return
}

func own() float64 {
	b, _ := os.ReadFile("/proc/self/stat")
	f := strings.Fields(string(b[bytes.LastIndexByte(b, ')')+1:]))
	a, _ := strconv.ParseFloat(f[11], 64)
	s, _ := strconv.ParseFloat(f[12], 64)
	return (a + s) * 10
}

// watch follows the event stream and says when an event with this in it came.
type watch struct {
	mu   sync.Mutex
	want map[string]chan time.Time
	seen map[string]time.Time
}

func (w *watch) follow() {
	c, err := net.Dial("tcp", *addr)
	if err != nil {
		panic(err)
	}
	k := make([]byte, 16)
	rand.Read(k)
	fmt.Fprintf(c, "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: %s\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: %s\r\n\r\n", host, base64.StdEncoding.EncodeToString(k))
	r := bufio.NewReaderSize(c, 1<<20)
	for {
		l, err := r.ReadString('\n')
		if err != nil {
			panic(err)
		}
		if l == "\r\n" {
			break
		}
	}
	go func() {
		const mark = "app.bsky.feed.post/"
		for {
			h := make([]byte, 2)
			if _, err := io.ReadFull(r, h); err != nil {
				return
			}
			n := uint64(h[1] & 127)
			if n == 126 {
				b := make([]byte, 2)
				io.ReadFull(r, b)
				n = uint64(binary.BigEndian.Uint16(b))
			} else if n == 127 {
				b := make([]byte, 8)
				io.ReadFull(r, b)
				n = binary.BigEndian.Uint64(b)
			}
			f := make([]byte, n)
			if _, err := io.ReadFull(r, f); err != nil {
				return
			}
			t := time.Now()
			w.mu.Lock()
			for at := bytes.Index(f, []byte(mark)); at >= 0; {
				rest := f[at+len(mark):]
				if len(rest) >= 13 {
					// Later events carry it again, in their tree nodes.
					if _, there := w.seen[string(rest[:13])]; !there {
						w.seen[string(rest[:13])] = t
					}
				}
				next := bytes.Index(rest, []byte(mark))
				if next < 0 {
					break
				}
				at += len(mark) + next
			}
			w.mu.Unlock()
		}
	}()
}

func quantile(v []float64, q float64) float64 {
	if len(v) == 0 {
		return 0
	}
	at := int(q * float64(len(v)))
	if at >= len(v) {
		at = len(v) - 1
	}
	return v[at]
}

func main() {
	lag := flag.Bool("lag", false, "follow the event stream and say how long after the request was sent its event came")
	flag.Parse()
	var d input
	if b, err := os.ReadFile(*in); err == nil {
		if err := json.Unmarshal(b, &d); err != nil {
			panic(err)
		}
	}
	if *view != "" {
		standIn()
	}
	w := &watch{seen: map[string]time.Time{}}
	if *lag {
		w.follow()
		time.Sleep(300 * time.Millisecond)
	}
	type result struct {
		took     []float64
		bytes    int64
		statuses map[int]int
		errs     []string
		sent     map[string]time.Time
	}
	results := make([]result, *conc)
	var ready, done sync.WaitGroup
	gate := make(chan struct{})
	var began time.Time
	var left int64 = int64(*count)
	var warmed, drawn int64
	ready.Add(*conc)
	done.Add(*conc)
	for n := 0; n < *conc; n++ {
		go func() {
			defer done.Done()
			res := &results[n]
			res.statuses, res.sent = map[int]int{}, map[string]time.Time{}
			next, k := ask(&d, n), dial()
			for i := 0; i < *warm; i++ {
				if s, _, err := k.do(next(i), nil); err != nil || s != 200 {
					res.errs = append(res.errs, fmt.Sprintf("warming up: %d %v %.150s", s, err, k.why.String()))
				} else {
					atomic.AddInt64(&warmed, 1)
				}
			}
			ready.Done()
			<-gate
			var keep bytes.Buffer
			for i := *warm; ; i++ {
				if *count > 0 {
					if atomic.AddInt64(&left, -1) < 0 || time.Since(began) >= *most {
						return
					}
				} else if time.Since(began) >= *dur {
					return
				}
				q := next(i)
				keep.Reset()
				var to *bytes.Buffer
				if *lag {
					to = &keep
				}
				time.Sleep(*pause)
				t := time.Now()
				if *rate > 0 {
					n := atomic.AddInt64(&drawn, 1) - 1
					due := began.Add(time.Duration((float64(n) + mrand.Float64()) / *rate * 1e9))
					if wait := time.Until(due); wait > 0 {
						time.Sleep(wait)
						t = time.Now()
					} else { // every connection was still waiting: that counts
						t = due
					}
				}
				s, b, err := k.do(q, to)
				took := time.Since(t)
				if err != nil {
					res.errs = append(res.errs, err.Error())
					k.c.Close()
					*k = *dial()
					if len(res.errs) > 20 {
						return
					}
					continue
				}
				if s == 200 && b < *least {
					s = 299
				}
				res.statuses[s]++
				if s != 200 {
					if len(res.errs) < 3 {
						res.errs = append(res.errs, fmt.Sprintf("status %d %.150s", s, k.why.String()))
					}
					continue
				}
				res.took = append(res.took, float64(took.Nanoseconds())/1e6)
				res.bytes += b
				if *lag {
					var got struct{ Uri string }
					json.Unmarshal(keep.Bytes(), &got)
					res.sent[got.Uri[strings.LastIndexByte(got.Uri, '/')+1:]] = t
				}
			}
		}()
	}
	ready.Wait()
	before, mine := usage(), own()
	shook := atomic.LoadInt64(&hellos)
	began = time.Now()
	stop, wrote, refused := make(chan struct{}), []float64{}, 0
	var writing sync.WaitGroup
	if *beside != 0 {
		writing.Add(1)
		go func() { defer writing.Done(); wrote, refused = writer(&d, stop) }()
	}
	close(gate)
	done.Wait()
	secs := time.Since(began).Seconds()
	close(stop)
	writing.Wait()
	after, mineAfter := usage(), own()
	var all, lags []float64
	var total int64
	statuses, errs := map[string]int{}, []string{}
	if *lag {
		time.Sleep(time.Second)
	}
	missing := 0
	for i := range results {
		all = append(all, results[i].took...)
		total += results[i].bytes
		for s, n := range results[i].statuses {
			statuses[strconv.Itoa(s)] += n
		}
		errs = append(errs, results[i].errs...)
		w.mu.Lock()
		for k, t := range results[i].sent {
			if at, ok := w.seen[k]; ok {
				lags = append(lags, float64(at.Sub(t).Nanoseconds())/1e6)
			} else {
				missing++
			}
		}
		w.mu.Unlock()
	}
	sort.Float64s(all)
	sort.Float64s(lags)
	n := float64(max(len(all), 1))
	sum := 0.0
	for _, x := range all {
		sum += x
	}
	if len(errs) > 5 {
		errs = append(errs[:5], fmt.Sprintf("and %d more", len(errs)-5))
	}
	out := map[string]any{
		"op": *op, "c": *conc, "spread": *spread, "ok": len(all), "statuses": statuses, "errors": errs, "seconds": secs,
		"per_second": float64(len(all)) / secs, "mean_ms": sum / n, "p50_ms": quantile(all, .5), "p90_ms": quantile(all, .9),
		"p99_ms": quantile(all, .99), "max_ms": quantile(all, 1), "bytes_each": float64(total) / n,
		"server_cpu_ms_each": (after.cpu - before.cpu) / n, "server_cores": (after.cpu - before.cpu) / 1000 / secs,
		"written_each": (after.written - before.written) / n, "wchar_each": (after.wchar - before.wchar) / n,
		"load_cores": (mineAfter - mine) / 1000 / secs, "reopened": reopened, "warmed": warmed,
	}
	if *beside != 0 {
		sort.Float64s(wrote)
		out["beside_ok"], out["beside_refused"], out["beside_p50_ms"], out["beside_p99_ms"] = len(wrote), refused, quantile(wrote, .5), quantile(wrote, .99)
	}
	if *view != "" {
		out["hellos"] = atomic.LoadInt64(&hellos) - shook
	}
	if *lag {
		out["lag_p50_ms"], out["lag_p99_ms"], out["lag_missing"] = quantile(lags, .5), quantile(lags, .99), missing
	}
	b, _ := json.Marshal(out)
	fmt.Println(string(b))
}

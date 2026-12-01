// A plain httputil.ReverseProxy, the pairing of net/http server and Transport
// that cloudflared and Caddy are built on, in front of the server.
//
// usage: goproxy LISTEN UPSTREAM   e.g. goproxy 127.0.0.1:26940 127.0.0.1:26930
package main

import (
	"log"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
)

func main() {
	target, err := url.Parse("http://" + os.Args[2])
	if err != nil {
		log.Fatal(err)
	}
	proxy := httputil.NewSingleHostReverseProxy(target)
	log.Fatal(http.ListenAndServe(os.Args[1], proxy))
}

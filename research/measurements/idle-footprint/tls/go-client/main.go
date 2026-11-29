package main

import (
	"fmt"
	"io"
	"net/http"
	"os"
)

func main() {
	url := "https://example.com/"
	if len(os.Args) > 1 {
		url = os.Args[1]
	}
	r, err := http.Get(url)
	if err != nil {
		fmt.Println("error:", err)
		return
	}
	b, _ := io.ReadAll(r.Body)
	fmt.Println(r.Status, len(b), "bytes")
}

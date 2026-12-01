// What indigo (the relay) makes of the DID documents in
// tests/repo-review5_atproto_key_first_match.rs.
//
// Run: GOPROXY=off GOFLAGS=-mod=mod go run .
package main

import (
	"encoding/json"
	"fmt"

	"github.com/bluesky-social/indigo/atproto/identity"
)

const did = "did:web:pds.example.com"
const key = "zQ3shnFTWh1gNCjm8evWZd6YBw4i9AMK8KWBG7NFwHi6ivDpW"

func main() {
	docs := []struct{ name, methods string }{
		{"first #atproto has no key", `[
			{"id":"#atproto","type":"Multikey","controller":"` + did + `"},
			{"id":"` + did + `#atproto","type":"Multikey","controller":"` + did + `","publicKeyMultibase":"` + key + `"}]`},
		{"first #atproto key unreadable", `[
			{"id":"#atproto","type":"Multikey","controller":"` + did + `","publicKeyMultibase":"zNotAKey"},
			{"id":"` + did + `#atproto","type":"Multikey","controller":"` + did + `","publicKeyMultibase":"` + key + `"}]`},
		{"control: only the good one", `[
			{"id":"` + did + `#atproto","type":"Multikey","controller":"` + did + `","publicKeyMultibase":"` + key + `"}]`},
	}
	for _, d := range docs {
		var doc identity.DIDDocument
		raw := `{"id":"` + did + `","verificationMethod":` + d.methods + `}`
		if err := json.Unmarshal([]byte(raw), &doc); err != nil {
			panic(err)
		}
		ident := identity.ParseIdentity(&doc)
		pub, err := ident.PublicKey()
		fmt.Printf("%s:\n", d.name)
		if err != nil {
			fmt.Printf("  PublicKey() -> error: %v\n", err)
		} else {
			fmt.Printf("  PublicKey() -> %s\n", pub.Multibase())
		}
	}
}

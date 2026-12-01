// Which #atproto key indigo takes from a DID document given on stdin.
package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/bluesky-social/indigo/atproto/identity"
)

func main() {
	var doc identity.DIDDocument
	if err := json.NewDecoder(os.Stdin).Decode(&doc); err != nil {
		fmt.Println("decode:", err)
		os.Exit(1)
	}
	ident := identity.ParseIdentity(&doc)
	key, err := ident.PublicKey()
	if err != nil {
		fmt.Println("indigo: no key:", err)
		return
	}
	fmt.Println("indigo: did:key:" + key.Multibase())
}

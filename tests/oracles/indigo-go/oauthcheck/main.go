// Signs in to Solar PDS with Bluesky's OAuth client for Go,
// github.com/bluesky-social/indigo/atproto/auth/oauth, which was written
// apart from their TypeScript one and sends the same things in other ways:
// it starts from a server's address, uses one assertion for a request and
// its repeat, and signs out with both tokens, one after the other.
//
//	oauthcheck <oauth-standin program> <store.db> <did> <handle> <account password>
//
// The library believes it speaks to https://pds.test. Its requests are
// carried to the server this starts, and what the server asks of the rest of
// the internet is answered here. Test use only.
package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"html"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"regexp"
	"strings"
	"time"

	"github.com/bluesky-social/indigo/atproto/atclient"
	"github.com/bluesky-social/indigo/atproto/atcrypto"
	"github.com/bluesky-social/indigo/atproto/auth/oauth"
	"github.com/bluesky-social/indigo/atproto/identity"
	"github.com/bluesky-social/indigo/atproto/syntax"
)

const origin = "https://pds.test"

var checked []string

func check(what string) { checked = append(checked, what) }

// must stops the program with what went wrong.
func must(err error, what string) {
	if err != nil {
		fmt.Fprintf(os.Stderr, "oauthcheck: %s: %v\n", what, err)
		os.Exit(1)
	}
}

func want(ok bool, format string, args ...any) {
	if !ok {
		must(errors.New("not as expected"), fmt.Sprintf(format, args...))
	}
}

// carrier takes what is sent to https://pds.test to where the server is.
type carrier struct{ address string }

func (c carrier) RoundTrip(req *http.Request) (*http.Response, error) {
	if req.URL.Scheme+"://"+req.URL.Host != origin {
		return nil, fmt.Errorf("nothing else is to be asked: %s", req.URL)
	}
	sent := req.Clone(req.Context())
	sent.URL.Scheme, sent.URL.Host = "http", c.address
	sent.Host = "pds.test"
	return http.DefaultTransport.RoundTrip(sent)
}

var (
	input = regexp.MustCompile(`<input\b[^>]*>`)
	name  = regexp.MustCompile(`\bname="([^"]*)"`)
	value = regexp.MustCompile(`\bvalue="([^"]*)"`)
)

// person reads the page at an address, fills it in and presses a button, and
// says where the browser is sent.
func person(client *http.Client, at, handle, password, action string) url.Values {
	page, err := client.Get(at)
	must(err, "opening the page")
	body, err := io.ReadAll(page.Body)
	must(err, "reading the page")
	want(page.StatusCode == 200, "the page: %d %s", page.StatusCode, body)
	form := url.Values{}
	for _, tag := range input.FindAllString(string(body), -1) {
		if n := name.FindStringSubmatch(tag); n != nil {
			v := value.FindStringSubmatch(tag)
			if v == nil {
				v = []string{"", ""}
			}
			form.Set(n[1], html.UnescapeString(v[1]))
		}
	}
	form.Set("handle", handle)
	form.Set("password", password)
	form.Set("action", action)
	req, err := http.NewRequest("POST", origin+"/oauth/authorize", strings.NewReader(form.Encode()))
	must(err, "making the form")
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	req.Header.Set("Origin", origin)
	req.Header.Set("Sec-Fetch-Site", "same-origin")
	answer, err := client.Do(req)
	must(err, "sending the form")
	defer answer.Body.Close()
	want(answer.StatusCode == 303, "the answer to the form: %d", answer.StatusCode)
	to, err := url.Parse(answer.Header.Get("Location"))
	must(err, "reading where the browser is sent")
	return to.Query()
}

func main() {
	if len(os.Args) != 6 {
		fmt.Fprintln(os.Stderr, "usage: oauthcheck <oauth-standin> <store.db> <did> <handle> <account password>")
		os.Exit(2)
	}
	program, store, handle, password := os.Args[1], os.Args[2], os.Args[4], os.Args[5]
	did := syntax.DID(os.Args[3])
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()

	// What apps say of themselves, by address.
	documents := map[string]any{}
	world, err := net.Listen("tcp", "127.0.0.1:0")
	must(err, "listening")
	go http.Serve(world, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		document, ok := documents[r.URL.RawQuery]
		if !ok {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		json.NewEncoder(w).Encode(document)
	}))

	server := exec.CommandContext(ctx, program, store, "pds.test", "http://"+world.Addr().String())
	server.Stderr = os.Stderr
	out, err := server.StdoutPipe()
	must(err, "starting the server")
	must(server.Start(), "starting the server")
	defer server.Process.Kill()
	line, err := bufio.NewReader(out).ReadString('\n')
	must(err, "waiting for the server")
	address := strings.TrimSpace(line[strings.LastIndex(strings.TrimSpace(line), " ")+1:])
	carried := &http.Client{
		Transport:     carrier{address},
		Timeout:       30 * time.Second,
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}

	directory := identity.NewMockDirectory()
	directory.Insert(identity.Identity{
		DID:      did,
		Handle:   syntax.Handle(handle),
		Services: map[string]identity.ServiceEndpoint{"atproto_pds": {Type: "AtprotoPersonalDataServer", URL: origin}},
	})

	scopes := []string{"atproto", "repo:app.bsky.feed.post?action=create"}
	local := oauth.NewLocalhostConfig("http://127.0.0.1:8080/callback", scopes)
	keyed := oauth.NewPublicConfig("https://go.example.com/client-metadata.json", "https://go.example.com/callback", scopes)
	key, err := atcrypto.GeneratePrivateKeyP256()
	must(err, "making a key")
	must(keyed.SetClientSecret(key, "one"), "giving the app its key")
	document := keyed.ClientMetadata()
	keys := keyed.PublicJWKS()
	document.JWKS = &keys
	documents[keyed.ClientID] = document

	for _, app := range []struct {
		kind   string
		config oauth.ClientConfig
		start  string
	}{
		{"an app under development, from a handle", local, handle},
		{"an app with a key, from the server's address", keyed, origin},
	} {
		client := oauth.NewClientApp(&app.config, oauth.NewMemStore())
		client.Client = carried
		client.Resolver.Client = carried
		client.Dir = directory

		page, err := client.StartAuthFlow(ctx, app.start)
		must(err, app.kind+": asking")
		_, err = client.ProcessCallback(ctx, person(carried, page, handle, password, "deny"))
		var refused *oauth.AuthRequestCallbackError
		want(errors.As(err, &refused) && refused.ErrorCode == "access_denied", "%s: said no: %v", app.kind, err)

		page, err = client.StartAuthFlow(ctx, app.start)
		must(err, app.kind+": asking again")
		data, err := client.ProcessCallback(ctx, person(carried, page, handle, password, "allow"))
		must(err, app.kind+": signing in")
		want(data.AccountDID == did, "signed in as %s", data.AccountDID)
		want(strings.Join(data.Scopes, " ") == strings.Join(scopes, " "), "was given %q", data.Scopes)
		session, err := client.ResumeSession(ctx, did, data.SessionID)
		must(err, app.kind+": taking up the session")
		api := session.APIClient()

		post := func(collection string) error {
			return api.Post(ctx, "com.atproto.repo.createRecord", map[string]any{
				"repo":       did,
				"collection": collection,
				"record":     map[string]any{"$type": collection, "text": "from Go", "createdAt": time.Now().UTC().Format("2006-01-02T15:04:05.000Z")},
			}, nil)
		}
		must(post("app.bsky.feed.post"), app.kind+": posting")
		var no *atclient.APIError
		err = post("com.example.note")
		want(errors.As(err, &no) && no.StatusCode == 403 && no.Name == "ScopeMissingError", "%s: writing what was not agreed to: %v", app.kind, err)

		_, err = session.RefreshTokens(ctx)
		must(err, app.kind+": refreshing")
		must(post("app.bsky.feed.post"), app.kind+": posting after refreshing")

		// A token of the wrong life: the library refreshes by itself when the
		// server says that the token is no good, and goes on.
		session.Data.AccessToken = session.Data.AccessToken[:len(session.Data.AccessToken)-4] + "AAAA"
		must(post("app.bsky.feed.post"), app.kind+": posting with a spoiled token")

		must(client.Logout(ctx, did, data.SessionID), app.kind+": signing out")
		want(post("app.bsky.feed.post") != nil, "%s: signed out, and still posting", app.kind)
		check(app.kind)
	}
	fmt.Printf("indigo's OAuth client for Go: %d kinds of app signed in, wrote, refreshed and signed out\n", len(checked))
	for _, what := range checked {
		fmt.Printf("  %s\n", what)
	}
}

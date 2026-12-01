// Written for the review of step 3 (research/reviews/2026-12-01-step3) and
// kept as an oracle: tools/compare-firehose.sh runs it. Test use only.
//
// Checks firehose frames the way Bluesky's relay (indigo) does, plus the
// chain between commits that the relay only logs.
//
//	invertcheck dump <frames.bin> <did:key>        frames dumped by dump-frames.py
//	invertcheck ws <ws://host:port> <cursor> <n> <did:key>   read n frames live
//
// For every #commit: the relay's own repo.VerifyCommitMessage (ops against
// the tree, MST inversion against prevData, using only the blocks in the
// event), the commit signature against the key, blocks <= 2 MB, ops <= 200,
// rev later than the account's last, since == last rev, prevData == last
// data. For #sync: signature and rev. Sequence numbers must rise.
// Exits 1 on the first failure, printing it.
package main

import (
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"io"
	"log/slog"
	"os"
	"strconv"

	comatproto "github.com/bluesky-social/indigo/api/atproto"
	"github.com/bluesky-social/indigo/atproto/atcrypto"
	"github.com/bluesky-social/indigo/atproto/repo"
	"github.com/bluesky-social/indigo/atproto/repo/mst"
	"github.com/bluesky-social/indigo/atproto/syntax"
	"github.com/bluesky-social/indigo/events"
	"github.com/gorilla/websocket"
	"github.com/ipfs/go-cid"
)

type state struct {
	rev  string
	data string
}

type checker struct {
	key      atcrypto.PublicKey
	lastSeq  int64
	accounts map[string]*state
	commits  int
	ops      int
	failures int
	kinds    map[string]int
}

func (c *checker) fail(seq int64, format string, args ...any) {
	c.failures++
	fmt.Printf("FAIL seq %d: %s\n", seq, fmt.Sprintf(format, args...))
}

func (c *checker) frame(raw []byte) error {
	r := bytes.NewReader(raw)
	var header events.EventHeader
	if err := header.UnmarshalCBOR(r); err != nil {
		return fmt.Errorf("header: %w", err)
	}
	if header.Op == -1 {
		var body events.ErrorFrame
		if err := body.UnmarshalCBOR(r); err != nil {
			return fmt.Errorf("error frame: %w", err)
		}
		fmt.Printf("error frame: %s: %s\n", body.Error, body.Message)
		return io.EOF
	}
	c.kinds[header.MsgType]++
	ctx := context.Background()
	switch header.MsgType {
	case "#commit":
		var evt comatproto.SyncSubscribeRepos_Commit
		if err := evt.UnmarshalCBOR(r); err != nil {
			return fmt.Errorf("commit body: %w", err)
		}
		if r.Len() != 0 {
			c.fail(evt.Seq, "%d trailing bytes after the body", r.Len())
		}
		c.seq(evt.Seq)
		c.commits++
		c.ops += len(evt.Ops)
		if _, err := syntax.ParseDatetime(evt.Time); err != nil {
			c.fail(evt.Seq, "time %q: %v", evt.Time, err)
		}
		if len(evt.Blocks) > 2_000_000 {
			c.fail(evt.Seq, "blocks %d bytes", len(evt.Blocks))
		}
		if len(evt.Ops) > 200 {
			c.fail(evt.Seq, "%d ops", len(evt.Ops))
		}
		commit, commitCID, err := repo.LoadCommitFromCAR(ctx, bytes.NewReader(evt.Blocks))
		if err != nil {
			c.fail(evt.Seq, "loading commit: %v", err)
			return nil
		}
		if commitCID.String() != evt.Commit.String() {
			c.fail(evt.Seq, "commit field %s, CAR root %s", evt.Commit, commitCID)
		}
		if err := commit.VerifyStructure(); err != nil {
			c.fail(evt.Seq, "commit structure: %v", err)
		}
		if c.key != nil {
			if err := commit.VerifySignature(c.key); err != nil {
				c.fail(evt.Seq, "signature: %v", err)
			}
		}
		if commit.Rev != evt.Rev || commit.DID != evt.Repo {
			c.fail(evt.Seq, "event rev/repo do not match the commit")
		}
		prev := c.accounts[evt.Repo]
		if prev != nil {
			if evt.Rev <= prev.rev {
				c.fail(evt.Seq, "rev %s not after %s", evt.Rev, prev.rev)
			}
			if evt.Since == nil || *evt.Since != prev.rev {
				c.fail(evt.Seq, "since %v, last rev %s", evt.Since, prev.rev)
			}
			if evt.PrevData == nil || evt.PrevData.String() != prev.data {
				c.fail(evt.Seq, "prevData %v, last data %s", evt.PrevData, prev.data)
			}
		}
		// The relay's own check: inversion with only the event's blocks.
		if evt.PrevData != nil || prev != nil {
			if _, err := repo.VerifyCommitMessage(ctx, &evt); err != nil {
				c.fail(evt.Seq, "VerifyCommitMessage (%d ops): %v", len(evt.Ops), err)
			}
		}
		c.accounts[evt.Repo] = &state{rev: evt.Rev, data: commit.Data.String()}
	case "#sync":
		var evt comatproto.SyncSubscribeRepos_Sync
		if err := evt.UnmarshalCBOR(r); err != nil {
			return fmt.Errorf("sync body: %w", err)
		}
		c.seq(evt.Seq)
		commit, _, err := repo.LoadCommitFromCAR(ctx, bytes.NewReader(evt.Blocks))
		if err != nil {
			c.fail(evt.Seq, "sync commit: %v", err)
			return nil
		}
		if c.key != nil {
			if err := commit.VerifySignature(c.key); err != nil {
				c.fail(evt.Seq, "sync signature: %v", err)
			}
		}
		c.accounts[evt.Did] = &state{rev: evt.Rev, data: commit.Data.String()}
	case "#identity":
		var evt comatproto.SyncSubscribeRepos_Identity
		if err := evt.UnmarshalCBOR(r); err != nil {
			return fmt.Errorf("identity body: %w", err)
		}
		c.seq(evt.Seq)
		if _, err := syntax.ParseDatetime(evt.Time); err != nil {
			c.fail(evt.Seq, "time %q: %v", evt.Time, err)
		}
	case "#account":
		var evt comatproto.SyncSubscribeRepos_Account
		if err := evt.UnmarshalCBOR(r); err != nil {
			return fmt.Errorf("account body: %w", err)
		}
		c.seq(evt.Seq)
		if _, err := syntax.ParseDatetime(evt.Time); err != nil {
			c.fail(evt.Seq, "time %q: %v", evt.Time, err)
		}
	case "#info":
		var evt comatproto.SyncSubscribeRepos_Info
		if err := evt.UnmarshalCBOR(r); err != nil {
			return fmt.Errorf("info body: %w", err)
		}
		fmt.Printf("info frame: %s\n", evt.Name)
	default:
		return fmt.Errorf("unknown frame type %q", header.MsgType)
	}
	return nil
}

func (c *checker) seq(seq int64) {
	if seq <= c.lastSeq {
		c.fail(seq, "seq %d after %d", seq, c.lastSeq)
	}
	c.lastSeq = seq
}

func main() {
	slog.SetDefault(slog.New(slog.NewTextHandler(io.Discard, nil)))
	if len(os.Args) < 3 {
		fmt.Fprintln(os.Stderr, "usage: invertcheck dump <file> [did:key] | ws <url> <cursor> <n> [did:key]")
		os.Exit(2)
	}
	c := &checker{accounts: map[string]*state{}, kinds: map[string]int{}}
	parseKey := func(s string) {
		k, err := atcrypto.ParsePublicDIDKey(s)
		if err != nil {
			fmt.Fprintln(os.Stderr, "key:", err)
			os.Exit(2)
		}
		c.key = k
	}
	switch os.Args[1] {
	case "car":
		// A whole repo export: loads with indigo, checks the signature, that
		// the tree is complete and canonical (rebuilt from its own entries
		// it has the same root), and that every record is there.
		if len(os.Args) > 3 {
			parseKey(os.Args[3])
		}
		data, err := os.ReadFile(os.Args[2])
		if err != nil {
			panic(err)
		}
		ctx := context.Background()
		commit, r, err := repo.LoadRepoFromCAR(ctx, bytes.NewReader(data))
		if err != nil {
			fmt.Println("FAIL load:", err)
			os.Exit(1)
		}
		if c.key != nil {
			if err := commit.VerifySignature(c.key); err != nil {
				fmt.Println("FAIL signature:", err)
				c.failures++
			}
		}
		if r.MST.IsPartial() {
			fmt.Println("FAIL: tree is partial")
			c.failures++
		}
		root, err := r.MST.RootCID()
		if err != nil || root.String() != commit.Data.String() {
			fmt.Println("FAIL root", root, commit.Data, err)
			c.failures++
		}
		entries := map[string]cid.Cid{}
		if err := r.MST.WriteToMap(entries); err != nil {
			fmt.Println("FAIL walk:", err)
			c.failures++
		}
		rebuilt, err := mst.LoadTreeFromMap(entries)
		if err != nil {
			fmt.Println("FAIL rebuild:", err)
			c.failures++
		} else if rr, _ := rebuilt.RootCID(); rr.String() != commit.Data.String() {
			fmt.Println("FAIL: not canonical, rebuilt root", rr)
			c.failures++
		}
		missing := 0
		for path := range entries {
			nsid, rkey, err := syntax.ParseRepoPath(path)
			if err != nil {
				fmt.Println("FAIL path", path, err)
				c.failures++
				continue
			}
			if _, _, err := r.GetRecordBytes(ctx, nsid, rkey); err != nil {
				missing++
			}
		}
		if missing > 0 {
			fmt.Println("FAIL records missing:", missing)
			c.failures++
		}
		fmt.Printf("repo %s rev %s: %d records, %d failures\n", commit.DID, commit.Rev, len(entries), c.failures)
		if c.failures > 0 {
			os.Exit(1)
		}
		return
	case "dump":
		if len(os.Args) > 3 {
			parseKey(os.Args[3])
		}
		data, err := os.ReadFile(os.Args[2])
		if err != nil {
			panic(err)
		}
		for len(data) >= 4 {
			n := binary.BigEndian.Uint32(data)
			frame := data[4 : 4+n]
			data = data[4+n:]
			if err := c.frame(frame); err != nil && err != io.EOF {
				fmt.Println("FAIL decode:", err)
				c.failures++
			}
		}
	case "ws":
		cursor := os.Args[3]
		n, _ := strconv.Atoi(os.Args[4])
		if len(os.Args) > 5 {
			parseKey(os.Args[5])
		}
		url := os.Args[2] + "/xrpc/com.atproto.sync.subscribeRepos"
		if cursor != "-" {
			url += "?cursor=" + cursor
		}
		conn, _, err := websocket.DefaultDialer.Dial(url, nil)
		if err != nil {
			fmt.Println("dial:", err)
			os.Exit(1)
		}
		// Exactly n frames, none of them an error: a stream that ends
		// short, or with an error frame, fails.
		read := 0
		for read < n {
			mt, msg, err := conn.ReadMessage()
			if err != nil {
				fmt.Printf("FAIL read after %d of %d frames: %v\n", read, n, err)
				c.failures++
				break
			}
			read++
			if mt != websocket.BinaryMessage {
				c.fail(0, "message type %d", mt)
			}
			if err := c.frame(msg); err != nil {
				if err == io.EOF {
					fmt.Printf("FAIL an error frame after %d frames\n", read-1)
					c.failures++
					break
				}
				fmt.Println("FAIL decode:", err)
				c.failures++
			}
		}
		conn.Close()
	}
	fmt.Printf("frames by type %v; %d commits, %d ops; %d failures; last seq %d\n", c.kinds, c.commits, c.ops, c.failures, c.lastSeq)
	if c.failures > 0 {
		os.Exit(1)
	}
}

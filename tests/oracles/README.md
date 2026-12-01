# oracles

Other implementations, run next to ours on the same input so the answers can
be compared. They are used only for testing and never linked into anything we
ship.

| folder | what it runs | licence |
| --- | --- | --- |
| `reference-ts` | The tree from Bluesky's reference implementation, `@atproto/repo` from npm, pinned in `package.json`; its firehose consumer, `@atproto/sync`; and its client library, `@atproto/api`, which the Bluesky app is built on | MIT or Apache-2.0 |
| `indigo-go` | Bluesky's relay code, `github.com/bluesky-social/indigo`, pinned in `go.mod`: the check a relay makes of each firehose commit, inverting it against the tree it says it follows | MIT or Apache-2.0 |

`tools/compare-reference.sh` generates a script of random tree operations with
ours, runs it through the oracle, and compares the root hash at every
checkpoint. It needs Node and a network connection the first time, to fetch
the package, so it is not part of `cargo test`.

`tools/compare-server.sh` and `tools/compare-firehose.sh` have the reference
check what a running server sends. The firehose is checked by both: the
reference consumer, and the relay's own check, which is the one that decides
whether the network takes a commit. The relay's check came in with the
review of step 3 (`research/reviews/2026-12-01-step3`), which wrote it and
found with it an update the reference consumer passed and a relay refuses.

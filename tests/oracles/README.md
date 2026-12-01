# oracles

Other implementations, run next to ours on the same input so the answers can
be compared. They are used only for testing and never linked into anything we
ship.

| folder | what it runs | licence |
| --- | --- | --- |
| `reference-ts` | The tree from Bluesky's reference implementation, `@atproto/repo` from npm, pinned in `package.json`; its firehose consumer, `@atproto/sync`; its client library, `@atproto/api`, which the Bluesky app is built on; and the `did:plc` library, `@did-plc/lib` | MIT or Apache-2.0 |
| `reference-pds` | Bluesky's reference PDS, `@atproto/pds`, and its PLC directory, `@did-plc/server`, pinned in `package.json`, run on this machine for accounts to move to and from | MIT or Apache-2.0 |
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

`tools/compare-client.sh` has the reference's client library sign in to a
running server and use it as the Bluesky app does
(`reference-ts/client-oracle.mjs`). What the client asks the AppView and
the chat service goes through the server to a stand-in on the same machine
(`reference-ts/appview-standin.mjs`), which checks each service token the
server makes with the reference's own verifier from
`@atproto/xrpc-server`. The relay's check then reads every commit the
client's writes made.

`tools/compare-plc.sh` has the reference's `did:plc` library make chains of
operations, some tampered with, and `solarpds plc check` must come to the
same end on each (`reference-ts/plc-oracle.mjs`). Then the reference must
take a genesis operation `solarpds plc genesis` made, and make the same one
from the same key.

`tools/compare-moving.sh` runs the reference PDS and PLC directory
(`reference-pds/run.mjs`) and moves an account from the reference PDS to
Solar PDS and back with `solarpds move-in` and `move-out`, checking the
directory, both servers' view of the account, and what each holds.

`tools/compare-validation.sh` runs the same reference PDS and writes the
same records to it and to Solar PDS, valid and invalid, and compares the
status, the error and what each says its lexicon check found.

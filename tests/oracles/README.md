# oracles

Other implementations, run next to ours on the same input so the answers can
be compared. They are used only for testing and never linked into anything we
ship.

| folder | what it runs | licence |
| --- | --- | --- |
| `reference-ts` | The tree from Bluesky's reference implementation, `@atproto/repo` from npm, pinned in `package.json`; its firehose consumer, `@atproto/sync`; its client library, `@atproto/api`, which the Bluesky app is built on; and the `did:plc` library, `@did-plc/lib` | MIT or Apache-2.0 |
| `reference-pds` | Bluesky's reference PDS, `@atproto/pds`, and its PLC directory, `@did-plc/server`, pinned in `package.json`, run on this machine for accounts to move to and from, and for the same OAuth questions to be put to both; and scripts that write down what its OAuth packages answer, for `tests/vectors/oauth` | MIT or Apache-2.0 |
| `reference-oauth` | Bluesky's OAuth clients for Node and for browsers, `@atproto/oauth-client-node` and `@atproto/oauth-client-browser`, pinned in `package.json`, the second in Chromium through `playwright-core` | MIT or Apache-2.0 |
| `spaces` | Bluesky's client for spaces, `@atproto/lex-space`, in the two versions people use, with the packages it stands on, pinned in `package.json`, against the servers of `reference-pds` and ours in every pairing | MIT or Apache-2.0 |
| `indigo-go` | Bluesky's relay code, `github.com/bluesky-social/indigo`, pinned in `go.mod`: the check a relay makes of each firehose commit, inverting it against the tree it says it follows; and its OAuth client for Go, in `oauthcheck` | MIT or Apache-2.0 |

`tools/compare-reference.sh` generates a script of random tree operations with
ours, runs it through the oracle, and compares the root hash at every
checkpoint. It needs Node and a network connection the first time, to fetch
the package, so it is not part of `cargo test`.

What is fetched from npm goes into `node_modules` beside each `package.json`.
Every script here first has `tools/oracle-packages.sh` hold what is there
against the lock file, and fetch it again if it is not that: a checkout from
before a pin was moved would otherwise go on asking the old version.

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
`@atproto/xrpc-server`. It asks for every method that the source of the
reference PDS, in `reference-pds`, says it answers itself about accounts and
servers, and none may reach that stand-in. The relay's check then reads every
commit the client's writes made.

`tools/compare-plc.sh` has the reference's `did:plc` library make chains of
operations, some tampered with, and `solarpds plc check` must come to the
same end on each (`reference-ts/plc-oracle.mjs`). Then the reference must
take a genesis operation `solarpds plc genesis` made, and make the same one
from the same key. `solarpds plc change`, `recover` and `activate` change DIDs at the
reference directory while others do the same with keys of every rank, up to and after
the 72 hours, and what they do and say has to be so there
(`reference-ts/plc-recover.mjs`). `solarpds announce` is run there as well: it has to
leave the DID as it was, and to refuse one that names another server. Last, the PLC directory that the tests of moving and of new
accounts have in the place of the real one, `tools/testkit/src/plc.rs`, and the
reference directory are put the same two thousand requests, with the clock moved
on between them, and must give the same answers (`reference-ts/plc-replay.mjs`).

`tools/compare-moving.sh` runs the reference PDS and PLC directory
(`reference-pds/run.mjs`) and moves an account, with a space it keeps and one
it only writes in, from the reference PDS to Solar PDS and back with `solarpds
move-in` and `move-out`, checking the directory, both servers' view of the
account, and what each holds, a birth date among it.

`tools/compare-leaving.sh` runs the same two and has an account leave Solar PDS
through a door that `solarpds let-out` opened, with the calls that a tool makes.
With `GOAT` set to the program, goat does it as well.

`tools/compare-validation.sh` runs the same reference PDS and writes the
same records to it and to Solar PDS, valid and invalid, and compares the
status, the error and what each says its lexicon check found. Then it uploads
the same files to both under right and wrong names, makes likes and follows
twice, saves a profile whose picture is named as in the network's first months,
and writes as much at once as may be, and compares what is kept. Then it gives
the account on each the same birth dates and compares what an app is told of
the owner's age. Last it has that app list and revoke the app passwords on each,
and compares what each server says of itself and where it sends whoever is to
change a password.

`tools/compare-oauth.sh` has three OAuth clients sign in to a running Solar
PDS, use what they are given and sign out: the reference's for Node
(`reference-oauth/oauth-oracle.mjs`), indigo's for Go
(`indigo-go/oauthcheck`), and the reference's for browsers in Chromium
(`reference-oauth/browser-oracle.mjs`), which also looks at the pages
themselves. There a second app asks for spaces, with a permission set and by
itself, and then uses them from its page with the reference's client for them
(`spaces/album.mjs`), which can read only what the server lets another site
read. The rest of the internet, the apps' documents and the permission sets
among it, is a stand-in on the same machine
(`reference-oauth/world.mjs`). `--no-browser` leaves the last out. Then the
reference PDS and Solar PDS are asked the same OAuth questions
(`reference-pds/oauth-oracle.mjs`), and every answer has to be the same or
be listed there with the reason it is not.

`tools/compare-spaces.sh` asks two servers about spaces, each by itself and
one about the spaces of the other, and each can be the reference PDS or Solar
PDS (`spaces/run.mjs`). What the reference says to itself is kept in
`spaces/expected`, and every answer has to be the same or be listed in
`spaces/kept.mjs` with the reason it is not. `spaces/README.md` has what is
asked and how to read a difference.

`reference-pds/client-vectors.mjs` and `scope-vectors.mjs` are run by hand,
when the reference changes: they write what it answers into
`tests/vectors/oauth`, which our own tests then read without it.

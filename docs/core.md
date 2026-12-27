# the core: what is built, how it is checked, what it costs

> **Status, 30 November 2026.** Step 1 of the [build plan](build-plan.md) is
> built: the part of a PDS that has to be right and has to travel. There is no
> server yet. Nothing here has run on ARM or been measured for power. The
> numbers below come from one x86-64 container and are counts, not timings,
> unless they say otherwise.
>
> *Since:* this page is as it was that day, and [the server](server.md) has
> been built on it. Three more crates are made the same way, with no operating
> system: `lexicon`, `oauth` and `space`, the last with the rules of
> [spaces](spaces.md). The continuous integration builds `repo`, `http`, `oauth`
> and `space` for a bare 32-bit RISC-V, and the image whose size is measured
> has the core and `http` in it and none of the others.

## what is there

Four crates, bottom to top. All four are `no_std`, forbid `unsafe`, and are
linted so that indexing, `unwrap` and `panic!` have to be written on purpose.

| crate | what it does | depends on |
| --- | --- | --- |
| [`crates/syntax`](../crates/syntax) | DIDs, handles, NSIDs, record keys, TIDs, repo paths. Checked views over strings the caller holds; nothing allocates | nothing |
| [`crates/drisl`](../crates/drisl) | Content identifiers; a strict DRISL decoder that borrows from its input; an encoder; an owned value type; a writer for the JSON form the HTTP API uses, and a reader for it | `sha2` |
| [`crates/mst`](../crates/mst) | The repo tree: a strict node decoder, lookup, a full structural walk, the nodes a commit must carry, and a tree that can be changed while reading only the nodes on the way to each key | `drisl` |
| [`crates/repo`](../crates/repo) | Signed commits, keys and signatures on both curves, CAR files, and applying a batch of writes with the check a relay will run on it | the three above, `k256`, `p256` |

A shipped build of all four pulls in 27 crates from outside the repo: `sha2`,
`k256`, `p256` and what they depend on. The hash accounts for 9 of them and
the two curves for the other 18.

Around them:

| | |
| --- | --- |
| [`tools/repocheck`](../tools/repocheck) | Verifies a repo export end to end, rebuilds its tree from its keys, and counts what a commit costs. Also writes a made-up repo for runs without a network |
| [`probes/footprint`](../probes/footprint) | Links every part of the core into a bare-metal RISC-V image, so "needs no operating system" is checked by a linker and the size is a number |
| [`budgets.toml`](../budgets.toml), [`tools/budget.py`](../tools/budget.py) | Ceilings for what the core may cost, and the script that measures them |
| [`tests/vectors`](../tests/vectors) | A pinned copy of the official interop test files, and a list of the ones not used yet with the reason for each |
| [`tests/oracles`](../tests/oracles), [`tools/compare-reference.sh`](../tools/compare-reference.sh) | The reference implementation's tree, fetched from npm and run next to ours on the same random operations. Test use only |
| [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) | Formatting, lints, tests, the bare-metal build, the vector check, the budgets, the comparison with the reference, and the tests of [the helper that reads a battery](battery.md) |

## how it is checked

The warning the build plan took from ezpds is that tests written against your
own reading of a protocol will pass while the code is wrong. So the checks are
arranged by where the expected answer comes from.

**Answers that came from someone else.**

- *The official vectors.* Every syntax file for the identifiers the base
  server parses, the data-model fixtures, key heights, common prefixes, the six
  signature cases (two valid, two high-S, two DER-encoded) and the did:key
  files. Twenty files are used. Twenty-three are not yet, and
  `tests/vectors/deferred.toml` gives the reason for each; a check fails if a
  file is in neither group.
- *Keys and signatures at the edges.* 80 signatures over chosen keys and
  messages, 50 to be judged and 54 public keys to be read or refused, on both
  curves, made or checked by a script with the arithmetic and RFC 6979 written
  out in it and no curve library. They and 2,000 more signatures were kept so
  that a change of the curve library shows if it changes any of them.
- *The six commit fixtures.* Each gives a set of keys, the root it must hash
  to, keys to add and delete, the root afterwards, and the exact tree nodes a
  commit event must carry. All six match on all three counts, with no node
  missing and none extra.
- *Seven real repo exports*, with the signing key for each taken from the PLC
  directory. Three are from Bluesky's hosts. Four are from servers that are
  not: one reports itself as Cocoon and one as pegasus, and two give only a
  version number, so what they run is not confirmed. For each of the seven,
  every block matches its hash, the commit's signature verifies, a strict
  walk of the tree passes, and every tree node and the commit encode back to
  the same bytes. The largest has 220,262 records in 58,724 nodes.
- *The same exports, rebuilt.* Inserting an export's keys in shuffled order
  into an empty tree gives the root hash the original server signed, for all
  seven. That was
  done in one pass, and again as a run of commits of 1 to 200 inserts each,
  reopening the tree from storage every time (2,155 commits for the largest
  repo). That repo's store ends with exactly 58,724 nodes, so no stale node
  is left behind.
- *The reference implementation, run side by side.*
  `tools/compare-reference.sh` writes a script of random adds, updates and
  deletes, with keys mined for tall trees, growing a tree and then emptying
  it again. It runs the script through our tree and through the reference
  TypeScript tree from npm, and compares the root hash at every checkpoint.
  Three seeds, 64,637 operations, 10,098 checkpoints: every root matches.

- *Records as JSON, against the servers that hold them.* `to_json` writes a
  stored record as the JSON that `getRecord` returns. For 720 records
  spread over four servers and every collection in four repos, what we would
  serve is the same JSON value, with the same CID, as what the record's own
  server serves. `tools/compare-getrecord.py` repeats this.
- *Every real record through JSON and back.* All 561,898 distinct records in
  the seven exports are written as JSON, read by a separate parser, turned
  back into bytes and compared with the original.
- *Our own JSON reader* (`from_json`, added for step 2), against the
  official data model vectors, against serde_json on 60,000 damaged inputs
  (anything one accepts the other must read the same, except where the data
  model's rules refuse what plain JSON allows), and on 20,000 random values
  written by `to_json` and read back. It has not been run over the real
  records; that is still serde_json's job in the check above.

**Answers from a second, simpler implementation of ours.**

- *Random operations against a model.* Seeded runs of inserts, updates and
  deletes, with keys mined to make tall trees that random hashing never
  produces. After every batch the root must equal that of a tree built from
  scratch by a separate routine that shares no code with insert or delete, a
  strict walk must read back exactly the model's contents, and the store must
  hold exactly the nodes of the current tree.
- *Random commits, checked from their own blocks.* Each commit is verified
  using only the blocks its event would carry, then again with operations
  left out or falsified, which must fail.

**Properties that need no oracle.**

- *Whatever the decoder accepts is canonical.* 300,000 seeded mutations of
  valid encodings and 200,000 strings of random bytes: if the result decodes,
  encoding it again must give the same bytes. Nothing may panic.
- *Hand-built bad input.* Nodes, trees, commits, keys and CAR files that break
  one rule each, with the error each must produce.

**Testing the tests.** `cargo-mutants` changes the code one small piece at a
time and reports which changes no test notices. It made 661 changes to the
four crates, of which 114 did not compile. Each of the other 547 is run
against the tests of its own crate only.

| | noticed | missed |
| --- | --- | --- |
| first run | 462 | 85 |
| after adding tests | 533 | 14 |

The first run was the useful one. Most of its 85 misses were error messages
no test read and small accessors no test called. The serious ones were whole
classes of bad input with no test at all: no test built a malformed tree
node, and none built a tree that breaks a structural rule, so the checks for
those could have been deleted without a failure. Tests for all of these were
added.

The 14 that remain were each read by hand. None changes what the code does:
ten join bits that never overlap with exclusive-or in place of or, and four
loosen a comparison that an earlier line has already decided. No test can
notice them. That reading is ours and has not been checked by anyone else.

## what it costs

Counts from `repocheck`, on the three exports from Bluesky's hosts. The raw
output for all seven is in
[`research/measurements/core`](../research/measurements/core).

**Checking a whole repo.** A strict walk with every node re-hashed.

| repo | records | tree nodes | layers | peak heap during the walk |
| --- | --- | --- | --- | --- |
| atproto.com | 1,906 | 527 | 7 | 8,552 bytes |
| bsky.app | 13,040 | 3,490 | 6 | 11,649 bytes |
| pfrazee.com | 220,262 | 58,724 | 10 | 19,230 bytes |

Memory follows the tree's height, not its size: 115 times the records took a
little over twice the memory.

**One commit.** The tree work only: no signing, no storage. Mean over 1,000
commits of each kind, taking the costliest of four kinds (a new post, a new
like, an edit and a delete at random places).

| repo | blocks read | tree nodes written | bytes of nodes written | peak heap, worst commit | allocations |
| --- | --- | --- | --- | --- | --- |
| atproto.com (7 layers) | 7.3 | 7.2 | 3,543 | 38,527 bytes | 190 |
| bsky.app (6 layers) | 6.3 | 5.8 | 5,671 | 57,152 bytes | 233 |
| pfrazee.com (10 layers) | 10.3 | 10.2 | 7,945 | 81,633 bytes | 343 |

This is the build plan's "work per write proportional to the tree's height"
target, measured: one block read per layer.

It also puts a number on something the plan had not counted. Every commit
rewrites one node per layer. On the largest repo a single write puts 4.5 to
8 KB of new tree nodes on disk and deletes ten old ones, next to a record of
a few hundred bytes. On an SD card that is the write load to plan for.

**Size.** The whole core, both curves included, links into a bare-metal
RISC-V image with 144,746 bytes of code and read-only data.

**Time,** for orientation only: on this x86-64 machine the tree work for one
commit took 50 to 130 microseconds and a secp256k1 signature about 80. A Pi
Zero 2 W will be slower by a factor nobody has measured yet.

`budgets.toml` holds a ceiling for each of these counts, measured on a made-up
20,001-record repo so that CI needs no network. A change that pushes one over
fails the build.

## what building it turned up

- **Which blocks a commit must carry.** The first version ran the change
  backwards, as the repository spec describes, and sent the nodes that needed.
  One official fixture then failed: it also lists the nodes leading to the
  records on either side of each changed key. That is what the reference
  implementation sends, and a relay may rely on it. The rule is now
  implemented as `covering_proof`. On random commits it names every node the
  reverse check reads and every new node, so nothing else has to be sent.
- **The curve library is more lenient than atproto.** It accepts a public key
  under a non-compressed point tag and pads a private key that is too short.
  Both are now refused before the library sees them. Low-S is enforced
  explicitly for both curves; the library does it for secp256k1 only.
- **A spec and its vectors disagree.** The NSID spec caps the domain authority
  at 253 bytes. The official vectors list a 283-byte one as valid, and the
  TypeScript and Go implementations only check the overall 317. We follow the
  vectors, so that we never refuse a collection the reference accepts.
- **The dependency budget is tight.** The build plan's list of dependencies
  resolves to 52 crates for 64-bit ARM, against a target of under 60, before a
  WebSocket layer or a JSON parser. The plan does not say who writes the JSON
  parser. Both will have to be ours or the target has to move.
- **A count is not a size.** Three decoders set memory aside for as many
  items as their input claimed to hold, and a comment in the code said that
  could never exceed the input's own size. It could: by a hundred times for a
  tree node, and by nearly a thousand for nested arrays, enough to stop a
  process with a small heap. The independent review found it. Half a million
  random inputs and the mutation run had not, because a reservation that is
  too large changes no answer. The decoders now reserve a small fixed amount,
  and a test measures it with a counting allocator.
- **JSON cannot tell a link from a map that looks like one.** One real repo
  holds 3,642 records in which a link or a byte string was stored the way
  JSON writes it: a map with the single key `$link` or `$bytes`. Written out
  as JSON these are indistinguishable from real links, for us and for every
  other server, and the record's own server serves them the same way we do.
  Nothing is lost when serving. But it means a record cannot always be
  rebuilt from its JSON, which matters for anything that edits a record by
  reading it and writing it back, and such a "link" is not one that blob
  tracking will see.
- **A tree node needed a width limit.** The spec suggests one and the first
  version had none. A review of the store showed why it matters: one
  two-megabyte node could claim tens of thousands of keys and take tens of
  megabytes to decode. A node now holds at most 256, at decode and in the
  tree's own writes, since a node written wider could never be read back.
  An honest repo meets that limit with probability about 1 in 10^32.
- **Every real record was canonical.** All 562,036 records in the seven
  exports pass the strict decoder: no floats, no unsorted keys, and every
  tree node has exactly the expected fields. Seven accounts are not the
  network, and all seven belong to people who build on the protocol. But
  across at least three implementations, nothing the strict choices refuse
  showed up, so strict checking on import is a reasonable place to start.
  One export carried eight blocks that are not part of the repo, which the
  spec allows and an import should skip.

## what is not done, and what is not known

- **No server, and JSON in one direction only.** Records can be written out
  as JSON. Reading JSON in, which a write needs, is not built, and nor is
  checking `$type` and blob references. The data-model vectors that need a
  JSON reader are deferred. Storage has since been started: see
  [the store](store.md).
- **Firehose frames and tokens.** The plan lists both in the core. Neither is
  written.
- **One outside implementation, not two.** The build plan asks for agreement
  with two others. The tree is compared with the reference TypeScript code
  side by side, and with what that code produced. It has not been compared
  with the Go implementation that Bluesky's relay uses, and the relay is the
  thing that will judge our commits. Running the relay itself against a
  development server is step 3.
- **Roots are compared side by side; block lists are not.** Which blocks a
  commit carries is checked against the six official fixtures and nothing
  larger.
- **Other servers' repos are not a clean test of other servers' code.** The
  four exports from outside Bluesky's hosts are from long-lived accounts.
  Such accounts usually started on a Bluesky host and moved, so much of each
  tree was first written by the reference and only kept by the new server.
  They show what those servers hold and serve today. They do not show what
  each writes from an empty repo.
- **Nothing on ARM, nothing about power.** The core builds for 64-bit ARM and
  for bare-metal RISC-V, and has run on neither.
- **Signing speed is untuned.** The curves are built without precomputed
  tables to keep them small. Whether that matters on the Pi needs measuring.
- **Timing side channels were not examined.** Signing relies on the RustCrypto
  crates' constant-time arithmetic. We have not audited that.
- **Records named by other hashes cannot be read.** The spec asks
  implementations to keep whatever link a tree node uses for a record. We
  accept only SHA-256, raw or DRISL, since we could not check a record
  against any other kind of name. A repo that uses one fails to load.
- **The owned value type is memory-hungry.** Decoded into `Value`, input can
  take up to about 60 times its encoded size, because every small item
  becomes a full value. The hot paths do not use it. The JSON layer will,
  and has to cap what it decodes or avoid the type.
- **The 2,000,000-byte limit on a commit event is not enforced yet.** The
  tree code sees CIDs, not records, so it cannot add up the total. Whoever
  assembles the event must.
- **Not read by a person.** The code was written by an AI assistant in one
  session. A second assistant was then asked to find bugs in it, without
  being shown the first one's conclusions. Its report, in short:
  - It found no fault in tree mutation, in the choice of proof blocks or in
    signature checking. It says it ran 2.8 million tree flushes against its
    own from-scratch builder, 2.9 million proof comparisons against its own
    port of the reference's rule, and several million mutated inputs.
  - It found the memory reservations described above, a key parser whose
    work grew with the square of its input and had no length limit, and a way
    for the tree to write a node with its keys out of order when the stored
    tree was already corrupt. All three are fixed and tested, and its own
    reproductions no longer reproduce.
  - It pointed out the two limits listed just above this one, and a comment
    that claimed more than the code checked. The comment is corrected.

  This is one more pair of eyes of the same kind, and its counts are its own
  claims. It is not a substitute for a person reading the code.

## running it

```sh
cargo test -p solarpds-mst        # one crate; the whole workspace takes minutes
tools/run-tests.py --workspace    # all of it, several programs at once
python3 tools/check-vectors.py    # every official test file accounted for
python3 tools/budget.py           # measure against budgets.toml
tools/compare-reference.sh        # side by side with the reference; needs Node
```

To check a real repo:

```sh
cargo build --release -p solarpds-repocheck
curl -o repo.car "https://<pds host>/xrpc/com.atproto.sync.getRepo?did=<did>"
target/release/repocheck repo.car --key <publicKeyMultibase from the DID document> --rebuild --bench 1000
```

The toolchain and the two extra targets are pinned in `rust-toolchain.toml`.

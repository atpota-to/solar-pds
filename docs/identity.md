# identity

> **Status, 1 December 2026.** The start of step 5 of the
> [build plan](build-plan.md). The core can make, sign and check the
> operations of a `did:plc` and write the DID document they describe, and
> the command line can check a DID's chain and make a new DID's first
> operation. Nothing is sent to the PLC directory yet, no rotation key is
> kept in the store, and no account has moved in or out.

## what a did:plc is

Almost every atproto account is a `did:plc`. The PLC directory,
`plc.directory`, keeps each one as a chain of signed operations. The first,
the genesis operation, names the DID: `did:plc:` and the first 24 letters of
the lowercase base32 SHA-256 of its DRISL encoding, signature included.
Each later operation names the one before by its CID and is signed by one of
the rotation keys the one before lists, the most powerful first. An
operation says the DID's rotation keys, its other keys (`atproto` signs its
repo), its other names (`at://` and its handle, first) and its services
(`atproto_pds` is where it is hosted). A tombstone ends the chain.

This is what moving an account between servers comes down to: an operation
that names the new server and the new server's signing key, signed by a
rotation key.

## what is built

[`crates/repo/src/plc.rs`](../crates/repo/src/plc.rs), in the core, so that
it needs no operating system:

| | |
| --- | --- |
| `State` and `State::operation` | what a DID is, and the unsigned operation that makes it so, after a given CID or as a genesis |
| `sign`, `tombstone` | a signature over an operation's DRISL encoding, without `sig`, with any key the core can sign with; a tombstone after a given CID |
| `did_for_genesis`, `cid` | the DID a genesis operation makes; the CID the next operation names |
| `check_log` | a chain as the directory gives it at `/<did>/log`: the first hashes to the DID and names no `prev`, each later one names the one before and is signed by one of its rotation keys, nothing follows a tombstone. It also reads the legacy `create` form some early DIDs began with, as the reference reads it |
| `document` | the DID document a state describes, as the directory serves it |

`check_log` checks a chain and does not judge between rival operations. The
directory does that: a rotation key higher in the list may undo an
operation signed by a lower one within 72 hours, and the directory's log
leaves out what was undone. A chain taken from it is the one that stands.

Signatures must be low-S, as atproto requires and the reference's library
requires for these.

The command line:

```text
solarpds plc check <did> <log.json|->
solarpds plc genesis <key-file> --handle <handle> --pds <url>
                     [--signing-key <did:key>] [--rotation-key <did:key>]...
```

`plc check` checks a DID's chain from a file or standard input and prints
the document. With network access to the directory,
`curl https://plc.directory/<did>/log | solarpds plc check <did> -` checks a
DID's whole history before its document is believed. `plc genesis` makes a
new DID's first operation and prints the DID and the operation; it sends
nothing.

## how it is checked

- **Against the reference library.**
  [`tools/compare-plc.sh`](../tools/compare-plc.sh) has `@did-plc/lib`
  1.0.0 make thirteen chains: a genesis alone, five operations with keys on
  both curves, one ended by a tombstone, one beginning with the legacy
  form, and nine tampered with or out of order. `solarpds plc check` comes
  to the same end on all thirteen: the same document, the tombstone, or a
  refusal. Then `solarpds plc genesis` makes a genesis operation, and the
  reference takes it and, from the same key, handle and PDS, makes the same
  operation and DID byte for byte. Signing is deterministic on both sides
  (RFC 6979), which is what makes that comparison possible.
- **Against the directory.** The chains of five real DIDs, as
  `plc.directory/<did>/log` gave them on 1 December 2026, check, and give
  the documents the directory serves for them. Three of the five, early
  personal accounts, begin with the legacy form. The three kept as test
  data in [`crates/repo/tests/data/plc`](../crates/repo/tests/data/plc) are
  Bluesky's own services: its moderation service, `bsky.app` and
  `safety.bsky.app`.
- [`crates/repo/tests/plc.rs`](../crates/repo/tests/plc.rs) checks those
  chains, their shorter beginnings, the same chains named for the wrong DID
  or reordered, and chains made here, changed, ended and tampered with.

## not done

- **Sending operations to the directory.** A genesis or an update goes to
  it as a POST to `https://plc.directory/<did>`. The outbound client can
  make that request; nothing calls it yet, and nothing here has reached the
  directory over TLS, since this session's network intercepts TLS with a
  certificate authority the program does not trust.
- **Rotation keys in the store.** The reference's PDS keeps a rotation key
  of its own for each account it made. Where Solar PDS keeps one, and
  whether the owner's own recovery key comes first, is still to decide.
- **Making an account with a new `did:plc`** from the command line, and
  **moving in and out**: creating an account for an existing DID, taking
  its repo and blobs from the old server, and the operation that names the
  new one. That is the rest of step 5, and its check is an account that
  moves from a reference PDS to this one and back.
- **Looking up `did:web`** documents.

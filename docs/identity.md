# identity

> **Status, 1 December 2026.** Step 5 of the [build plan](build-plan.md)
> is under way. The core makes, signs and checks the operations of a
> `did:plc` and writes the DID document they describe. The store keeps a
> rotation key of its own, and `create-account` makes an account with a new
> `did:plc`, sent to the PLC directory and read back from it; the reference
> directory, run on this machine, has taken such operations. No account has
> moved in or out yet.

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

The store keeps one rotation key for all its accounts, made the first time
it is needed, as the reference PDS keeps one for the whole server
(`Store::plc_rotation_key`); it is never given out of a store whose files
others can read. [`crates/server/src/plc_directory.rs`](../crates/server/src/plc_directory.rs)
asks the directory for a DID's operations and checks them whole before
believing them, and sends it new ones.

The command line:

```text
solarpds create-account <store> --handle <handle> --hostname <name> [--plc <url>]
                        [--recovery-key <did:key>]...
solarpds plc check <did> <log.json|->
solarpds plc genesis <key-file> --handle <handle> --pds <url>
                     [--signing-key <did:key>] [--rotation-key <did:key>]...
```

`create-account` with a handle and this server's host name makes an
account with a new `did:plc`. Its first operation names the handle, the
server at `https://<hostname>` and a new key for the repo, which is not
the rotation key; lists any `--recovery-key`s, the owner's own, ahead of
the store's rotation key, which signs it; and goes to the directory, `--plc`
or `https://plc.directory`. The account is made only once the directory
gives the operation back and it checks. With a recovery key, the owner can
take the account back from this server without it; with none, only the
store's key can move it.

`plc check` checks a DID's chain from a file or standard input and prints
the document. With network access to the directory,
`curl https://plc.directory/<did>/log | solarpds plc check <did> -` checks a
DID's whole history before its document is believed. `plc genesis` makes a
new DID's first operation and prints the DID and the operation; it sends
nothing.

## account status

An account is active, or deactivated: as when it has moved away, or is
being moved in and is not yet ready. Schema version 8 keeps which.
`solarpds deactivate <store> <did>` and `solarpds activate <store> <did>`
change it, and the firehose tells relays, as the reference tells them: an
`#account` event when an account is deactivated, and on activation an
`#account` event, an `#identity` event and a `#sync` event carrying the
signed commit, so that a relay that has never seen the repo can start from
it. Activation is refused while the stored DID document names another key
than the one the store signs with, since relays would refuse the repo.

A deactivated account, as in the reference: `getRepoStatus` and `listRepos`
say `active: false` and `status: deactivated`; the sync calls answer
`RepoDeactivated`; its records and description are not found; it may sign
in, and a session says it is not active, since whatever is moving it needs
one; and its writes are refused, `AccountDeactivated`. Checked by
[`crates/store/tests/writes.rs`](../crates/store/tests/writes.rs) and
[`crates/server/tests/deactivated.rs`](../crates/server/tests/deactivated.rs).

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
- **Against the reference directory.** `tools/compare-plc.sh` also runs
  `@did-plc/server` 0.0.1, the reference directory, with its in-memory
  database, and makes two accounts with new DIDs against it, one with a
  recovery key: it takes both first operations, checking them with the same
  library plc.directory uses, and gives back the rotation keys and PDS made
  here. A cargo test does the same against a stand-in directory, and one
  that refuses, which leaves no account behind.

## not done

- **The real directory.** Nothing here has reached plc.directory over TLS,
  since this session's network intercepts TLS with a certificate authority
  the program does not trust; the reference directory has been reached on
  this machine over plain HTTP.
- **Changing a DID**: a new handle, a new signing key, a new host. The core
  makes such operations; nothing here sends one yet.
- **Moving in and out**: creating an account for an existing DID, taking
  its repo and blobs from the old server, and the operation that names the
  new one. That is the rest of step 5, and its check is an account that
  moves from a reference PDS to this one and back.
- **Looking up `did:web`** documents.

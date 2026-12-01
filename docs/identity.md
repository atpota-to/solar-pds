# identity

> **Status, 1 December 2026.** Step 5 of the [build plan](build-plan.md)
> has met its check on this machine: an account moved from the reference
> PDS to Solar PDS and back, with the reference PLC directory between them
> (`tools/compare-moving.sh`). The core makes, signs and checks the
> operations of a `did:plc`; the store keeps a rotation key of its own;
> `create-account` makes an account with a new `did:plc`; accounts can be
> deactivated and activated; and `move-in` and `move-out` move an account.
> None of it has met the real PLC directory or a real PDS over the
> internet.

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
say `active: false` and `status: deactivated`; the sync calls and
`describeRepo` answer `RepoDeactivated`, except that the account's own
access token may still read its repo; its records are not found and its
handle does not resolve here; it may sign in, and a session says it is not
active, since whatever is moving it needs one; and its writes are refused,
401 `AccountDeactivated`. Checked by
[`crates/store/tests/writes.rs`](../crates/store/tests/writes.rs),
[`crates/server/tests/deactivated.rs`](../crates/server/tests/deactivated.rs)
and `review11_deactivated_answers.rs`, the last against what the reference
PDS answered when the review of 53edacf ran it.

## moving in and out

Moving an account is the migration the reference describes, done by the
command line on both ends that are this server's own.

```text
solarpds move-in <store> --from <pds url> --handle <handle> --password <password|->
                 --hostname <name> [--plc <url>] [--recovery-key <did:key>]...
                 [--token <code>] [--leave-missing-blobs]
solarpds move-out <store> <did> --to <pds url> --password <password|-> [--handle <handle>]
                  [--email <email>] [--invite <code>] [--plc <url>]
```

A password given as `-` is read from the first line of standard input,
which keeps it out of the shell's history and the list of processes, for
instance with `read -rs pw; printf '%s\n' "$pw" | solarpds move-in ...
--password -`.

`move-in` runs twice. The first run signs in to the old server with the
account's password; a full password, since an app password may not change
an identity. It copies the repo straight from the connection into the
store, checked whole and against the key the DID names; then each blob
the records name, asked for by its CID and taken in as it comes; then the preferences, the birth date
included. The account is here, deactivated, with a new signing key. Last,
the old server is asked to email the account a code, and the run says how
many blobs the records refer to are still not here. Run again without
`--token`, it carries on where it left off: blobs already here are not
fetched again, and a repo older than the old server's, as an account that
moved away from here and was written to since leaves behind, is copied
again in place of the old one. A repo here newer than the old server's is
refused rather than copied over, and so is a move while the directory
names this server: then either a move here is under way, and running the
second half again finishes it, or the account here is the one that counts
and is to be activated. Bytes the old server gives back for a blob that
are not that blob, and a blob it will not give, are said and passed over,
and the rest still come. The second run, with
`--token` and the code, refuses if anything has been written to the old
server since the copy, which would be lost, or if a blob the records refer
to is not here, unless `--leave-missing-blobs` is given for one the old
server has lost for good; has the old server sign the
operation that names this server at `https://<hostname>`, this store's
rotation key after any `--recovery-key`s, and the new signing key, and
keeps the rest of the DID as it was; checks that operation follows the
chain and says what was asked; sends it to the directory and reads it back;
keeps the new document; activates the account here; and deactivates it
there. If the directory gives no answer, the run says to run the same
command again: once the directory names this server with this store's
keys, that finishes the move whatever else has happened, and says what the
old server took since the copy and which blobs are missing.

`move-out` needs no code, since the store's own rotation key signs the
move. It makes the account on the new server with a token signed by the
account's key, which shows the account is the DID's, or signs in there if
the account is there already, as when moving back. Then it deactivates the
account here, so that a write made while the move runs is refused rather
than left behind. It sends the repo, written to a file beside the store
and sent from it; the blobs the new server says it is missing; and the
preferences. If anything fails before the directory can have taken the
operation, because it was never sent or the directory refused it, the
account is made active here again. If it was sent and no answer says
whether it was taken, the account stays deactivated here, so that it is
never active in two places, and the command says what to look at in the
directory and what to run. It signs the operation the new
server recommends, keeping any other rotation keys, such as the owner's
recovery key, ahead of the new server's; checks and sends it; and
activates the account there.

A handle another account here holds is refused before anything is sent to
the directory, by `create-account`, `move-in` and `move-out` alike: once an
operation is in the directory it cannot be taken back.

Repos and blobs go through as they come, not held in memory: the outbound
client hands an answer's body to the store as a reader, and sends a body
from a file. Only `did:plc` accounts move: a `did:web` names its server in
its own domain's document.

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
- **Moving, against the reference PDS.** [`tools/compare-moving.sh`](../tools/compare-moving.sh)
  runs `@atproto/pds` 0.6.1 and `@did-plc/server` 0.0.1 on this machine.
  The reference PDS makes an account and writes two posts, one with an
  image, and preferences; `move-in` brings it here, with the code the
  reference would have emailed read from its database, and the commit
  arrives unchanged, with its image; a post is written here; `move-out`
  takes it back, and the reference then holds all three posts. A post is
  written on the reference and `move-in` brings the account here again,
  over the copy moving out left behind, with all four posts. At each end
  the directory names the right server and keys, and the account is active
  on one side and deactivated on the other.
- [`crates/cli/tests/moving_safely.rs`](../crates/cli/tests/moving_safely.rs)
  and the `review11_move_*` tests run the moves against stand-ins for the
  directory and the other PDS: a first run cut short in the blobs, bytes
  that are not the blob asked for, an account moved back in, a write while
  `move-out` runs, and a `move-out` the new server stops.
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
- **Changing a DID** in place: a new handle, a new signing key. The core
  makes such operations and `move-out` sends one; there is no command for
  them alone yet.
- **Moving to or from a real server.** Only the reference PDS on this
  machine has been tried. A real move goes over HTTPS to a real PDS and
  the real directory, with a real email code.
- **Moving through the server's own API.** Migration tools such as `goat`
  ask the old and new servers' XRPC methods (`createAccount` with a service
  token, `importRepo`, `getRecommendedDidCredentials`, `signPlcOperation`,
  `activateAccount`, `deactivateAccount`); this server does not answer
  those yet, so only its own command line can move an account in or out.
- **A move interrupted** half way, after the operation is sent and before
  the account is activated, is finished by running `activate` and
  `deactivate` by hand.
- **Looking up `did:web`** documents.

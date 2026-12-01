> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given one commit, 31de3cc, and not the author's notes, and
> asked what was wrong with it. What was done about each finding is in
> [docs/server.md](../../../docs/server.md#what-a-review-of-31de3cc-found).
> The files in [`tests/`](tests) are copied into the crates as
> `review6_<name>.rs`; one is changed in its setup and says why.

# Review of 31de3cc (scope: `git diff a946f79 31de3cc -- crates`)

Every finding below has a failing test in `tests/` or a transcript in
`probes/`. Each test file is named `<crate dir>-<name>.rs` and is meant to be
copied to `crates/<crate dir>/tests/<name>.rs` and run with
`cargo test -p solarpds-<crate dir> --test <name>`. I ran each one at
31de3cc and at its parent a946f79 (in separate checkouts with separate
target directories). With all eight files added, `cargo test --workspace` at
31de3cc gives 289 passed and 11 failed, and the 11 are exactly the tests
added here: the commit's own tests all pass.

"Regression" below means the test passes at a946f79 and fails at 31de3cc.
"Pre-existing" means it fails at both. `probes/run-tests.sh <checkout>
<target dir>` copies the tests into a checkout and runs each;
`probes/run-tests-31de3cc.txt` and `probes/run-tests-a946f79.txt` are its
output at the two commits. Timings and counts in the messages vary a little
from run to run.

## Findings, most serious first

### 1. Anyone in the relay's /24 or /48 can end its live subscription at will (regression)

`crates/server/src/serve.rs:567-570`, in `SubscriberPlace::take`.

When the newcomer's group (an IPv4 /24 or IPv6 /48) already holds
`subscribers_per_group` (4) places, the newcomer takes the place of the
group member heard from least recently. This branch runs before the
`max_subscribers` check (line 571), so it fires with most places free, and
unlike the per-address branch nothing suggests the place it takes is the
newcomer's own earlier connection. Cloud hosts commonly give each machine a
/64 out of a /48 shared by many customers (I believe Hetzner Cloud does; I
have not checked others), and an IPv4 /24 of VMs is likewise shared by
unrelated customers. Someone with two machines in the relay's block opens three
subscriptions, pings them (or just opens them after the relay last pinged),
and opens a fourth: the relay, which pings every 30 s, is the least lately
heard and is closed. They can repeat this every time the relay comes back.

Proof: `tests/server-group_neighbour_kicks_relay.rs`, two tests (IPv4 /24
and IPv6 /48), both fail at 31de3cc and pass at a946f79:

```
the relay at 203.0.113.9, which had just pinged, lost its place to 203.0.113.78,
a different address that merely shares its group, while 12 of 16 places were free
the relay at 2a01:4f8:c17:1::1, which had just pinged, lost its place to
2a01:4f8:c17:3::1, a different address that merely shares its group, while 12 of 16 places were free
```

How much it hurts: indigo's relay (`cmd/relay/relay/slurper.go`,
`subscribeWithRedialer`) redials at once after a subscription that was up
ends; it only backs off when the dial itself fails. So each kick costs the
relay a reconnect and a replay from its cursor, and someone kicking in a
loop keeps the relay in a tight reconnect loop that delivers events only in
the moments between kicks. I did not measure the replay cost.

Smallest fix I would suggest: at the group limit, take only a place of the
newcomer's own address, or a group member that is already past
`Limits::quiet`; otherwise refuse as a946f79 did. The point of the commit's
`one_ipv6_site_cannot_keep_the_relay_out` still holds with that (the relay
comes from another group and gets in), but its setup asserts a 101 for each
of the sixteen clients from one /56; the fifth and later would then be
refused, so that assertion would have to change.

### 2. Three well-behaved clients behind one address throw each other out without end (regression)

`crates/server/src/serve.rs:558-566`.

At its address's limit (2) a newcomer takes the place of that address's
least lately heard subscriber, on the guess that it is the same client
coming back after its connection died. Behind one address there are often
several clients (a self-hoster's relay, Jetstream and AppView on one box;
anything behind one NAT). Each live subscriber that is closed reconnects,
closes another live one, and so on. With indigo's immediate redial this is
a loop at network speed.

Proof: `tests/server-shared_address_churns.rs`. Three clients at one
address, each pinging every 100 ms and reconnecting when closed:

```
in 3 s, live subscriptions that were pinging every 100 ms lost their places 60 times
(lost, refused per client: [(25, 0), (18, 0), (17, 0)]); three clients behind one address never settle
```

At a946f79 the third is refused and nothing is lost (the test passes).

Smallest fix: take the address's own place only if it is past
`Limits::quiet` (a dead connection gets there within a minute); otherwise
refuse as before. The commit's `a_relay_whose_old_subscriptions_died_gets_back_in`
still passes with that, since its dead places are past `quiet` when the
relay returns. A relay whose connections died less than a minute ago would
be refused until they age, which with indigo's dial backoff (2 s, 4 s, ...)
means about a minute. `one_address_cannot_keep_others_out` in
`firehose.rs` asserts the current behaviour (a third from one address takes
a silent place at once) and would have to wait for `quiet` instead.

Findings 1 and 2 get worse when there is a public hop in front of the local
proxy, such as Cloudflare's proxy in front of nginx or Caddy: the proxy next
to the server appends the CDN edge's address, which is public, so every
client coming through one edge (and, for the group rule, one edge /24)
counts as one client. I have not checked how Cloudflare spreads its
connections to an origin over edge addresses, so I am unsure how often
unrelated clients would share one.

### 3. A blob cleanup cut short leaves rows whose files are gone, and a post can then take one up (regression)

`crates/store/src/blob.rs:572` (the file is removed before the commit at
:576); `crates/store/src/lib.rs:166` ignores the cleanup's errors;
`crates/store/src/write.rs:502` checks only that the row exists.

`clear_unused_blobs` now removes each file inside the transaction that
deletes its row. If the process stops before the commit (a CLI command
killed or interrupted while the server runs, or the commit failing, for
example on a full disk, which `Store::open` ignores), the rows come back and
the files do not. The comment says such a row "is never served, and the next
opening of the store removes it", but the running server opened the store
long before and does not open it again, and `Store::write` accepts a record
that refers to a blob as soon as its row exists. The blob is then referred
to, served, and missing for good. This breaks the promise in `add_blob`'s
documentation (blob.rs:353): "a power cut can leave a stray file and never
a missing one".

Proof: `tests/store-cleanup_cut_short_loses_files.rs`. The cleanup runs in
a second process (the test binary run again, opening the store) and is
killed once files start to go:

```
after a cleanup cut short, 38 of the 20000 rows left have no file (19962 files left);
a post showing one of them, bafkreiaaajiuetrztwp7fj4diwwinnnwbqq2guhg4rczuuk3avrqxbt4gu,
was accepted (Ok(Committed { seq: Some(4), ... })), and the blob is served from
Some(".../s.db.blobs/did:plc:kkkk.../bafkreiaaajiuetrztwp7fj4diwwinnnwbqq2guhg4rczuuk3avrqxbt4gu"),
which does not exist
```

How many rows lose their files depends on when the kill lands (4 to 94 in
my runs). At a946f79 the same kill leaves stray files with no rows (0 rows,
about 19,970 files), which is what the commit set out to fix, and no row
without its file, so the test passes there.

Smallest fix: make `blob_held` (and `blob`) treat a row whose file is
missing as not here. A record then gets `BlobNotFound`, the client uploads
again, and the next cleanup removes the row. The stray-file problem the
commit fixed stays fixed.

### 4. Taking a blob in empties another process's scratch file when their names meet, and that blob is kept damaged under its CID (pre-existing, in code this commit rewrote)

`crates/store/src/blob.rs:400-411`.

Scratch files are named `.incoming-<pid>-<counter>`, the counter starting
at 0 in every process, and opened with `File::create`, which truncates an
existing file, before the lock is taken. Two processes with the same pid
meet: `clear_stale` itself says locks must work "for processes in other
containers too, whatever their process numbers", and two `solarpds blobs`
commands started with `docker run` are each pid 1. The second empties the
first's file under the first's lock and then waits for the lock; the first
goes on writing past the hole, hashes what it read rather than what is on
disk, and renames the file into place under its CID. The new
lock-check-retry loop does not help, because the damage is done by the
`create` before the lock.

Proof: `tests/store-scratch_name_truncates_another.rs` (in one process: the
test holds a locked scratch file under the name the store will pick):

```
while another process held its scratch file locked, taking a blob in here cut it to 0 bytes;
that process's file now starts with 65536 zero bytes where its data was (this take-in: Ok(()))
```

And for real, `probes/scratch-collision-two-pid1.sh` and its transcript
`probes/scratch-collision-two-pid1.txt`: two `solarpds blobs` runs, each
pid 1 in its own PID namespace (`unshare --pid --fork`), the second started
30 ms after the first. The 100 MB blob is stored as
`bafkreidpr4pko5kg6cj2kl4q4mfo5hfur2i2qgc562wvvt7u3gbtwtw5oe` with
6,881,280 leading zero bytes, and its sha256 differs from the input's. It
happened in all four runs I made.

Smallest fix: open the scratch file with
`OpenOptions::new().write(true).create_new(true)` and take the next name on
`AlreadyExists` (and add something random to the name). That also means the
"used after four failed checks" path can never use a file that belongs to
someone else.

### 5. The TCP keepalive set on subscriber sockets does not find a vanished client behind the local proxy

`crates/server/src/serve.rs:1131-1141`.

The comment says the kernel's probes find a client that vanished without
closing. Behind a proxy on the same machine (the deployment the code
describes elsewhere: "The proxy in front is on the same machine"), the
server's socket is connected to the proxy, whose kernel answers every
probe, so the place and its two threads stay for as long as the proxy keeps
its own side, which for a proxy with no idle timeout on upgraded
connections is for ever. Also, `with_retries` is not set, so with Linux's
default of 9 probes a dead direct client is found after 120 + 9 x 30 = 390 s;
the comment's "after two quiet minutes, every 30 s" is when probing starts,
not when the place is freed.

Proof: `probes/keepalive-behind-proxy.py` and
`probes/keepalive-behind-proxy.txt`. One subscriber connects straight to the
server, one through a plain local TCP forwarder; then iptables drops every
packet to and from both clients' ports. The server's socket to the direct
client counts unanswered probes (2 at 180 s, 8 at 360 s) and is gone by
420 s. Its socket to the forwarder has its probes answered (0 unanswered
throughout) and is still there at 480 s, when the probe stops:

```
--- t = 360 s
    peer 127.0.0.1:54884  timer keepalive in 1 s  unanswered keepalive probes 0
    peer 192.0.2.2:56256  timer keepalive in 5 s  unanswered keepalive probes 8
--- t = 420 s
    peer 127.0.0.1:54884  timer keepalive in 62 s  unanswered keepalive probes 0
--- t = 480 s
    peer 127.0.0.1:54884  timer keepalive in 2 s  unanswered keepalive probes 0
```

This matters less than findings 1 to 4: when places run short the dead
subscriber is displaced after `Limits::quiet` anyway. What leaks is the two
threads and the socket per dead subscriber.

Smallest fix: say in the documentation that the proxy must time out or keep
alive its client side, and set `with_retries` to what the comment means. A
real fix would be a server-side websocket ping on a quiet subscription,
which the design (no timers) avoids.

### 6. A per-address or per-group limit of 0 turns off `max_subscribers` (new code)

`crates/server/src/serve.rs:558-570` and :594.

With a limit of 0, the first or second branch is always taken, finds no
place of its own to give up, leaves `gone` as `None`, and the newcomer is
let in without the `max_subscribers` check, which only the third branch
makes. The program itself uses `Limits::default()`, so only users of the
library (public struct, public fields) are affected.

Proof: `tests/server-zero_limit_ignores_max.rs`: "8 subscribers admitted
with max_subscribers = 2", for both limits. (At a946f79 a per-address limit
of 0 refused everyone with an address, and there was no group limit, so
this file does not compile there.)

Smallest fix: when those branches find nothing to give up, fall through to
the `max_subscribers` branch instead of admitting.

### 7. Trimming walks the whole far-ahead run on every commit

`crates/store/src/write.rs:282-287`.

The new query (`SELECT seq, time FROM event WHERE seq > ?1 AND time <= ?2
ORDER BY seq LIMIT 1`) has no index on `time` to use, so SQLite walks the
table from the run's start until it finds an event that is not far ahead.
When the clock is behind by more than three days, every real event is far
ahead and the first one it can use is the event this commit just appended,
so each commit walks the whole log, up to `MAX_EVENTS_KEPT` (20,000) rows,
inside the write transaction, until the clock has run three days. The same
happens for three days after a clock that was ahead for a long time is put
right. a946f79 read 65 rows a commit. It is bounded, so not unbounded, but
it is up to 300 times the old read.

Proof: `tests/store-trim_scans_far_ahead_run.rs` (20,000 events of 3 KB,
stamped a day back or a year ahead, then 30 commits):

```
31de3cc, release: per commit 3.0 ms with the log a day old, 28.2 ms with it a year ahead
31de3cc, debug:   5.7 ms against 36.3 ms   (test fails: more than twice)
a946f79, debug:   9.0 ms against 8.1 ms    (test passes)
```

Smallest fix: bound the search (for example `AND seq <= ?1 + 1024`) and
leave a run longer than that to the count rule. That gives up the
time-based trimming only for runs over 1,024 events, which the clock cases
in the commit's own test (two events) do not reach. I am not sure 1,024 is
the right number.

### 8. Stopping at the first `#atproto` method does not stop `Store::write` signing commits that relays refuse (pre-existing; the commit's stated reason is not addressed)

`crates/store/src/write.rs:468` with `crates/repo/src/keys.rs:316-326`.

The test added with this change says the problem was that "`Store::write`'s
check, there to refuse commits every relay would refuse, passes them".
`atproto_key` now returns `None` for a document whose first `#atproto`
method has no usable key, but `Store::write` refuses only
`atproto_key(&doc).is_some_and(|named| named != key.public())`, so `None`
passes and the commit is signed and sent out. A store holds such a
document if `solarpds identity --any-key` put it there, or if an earlier
version (which took the later method) accepted it.

Proof: `tests/store-first_atproto_method_without_key.rs` (fails at both
commits): "a commit was signed although the document's first #atproto
method has no key, so no relay can verify it: Ok(Committed { ... })".

Smallest fix: in `Store::write`, when the document is here and has an
`#atproto` method but `atproto_key` finds no usable key, refuse
(`KeyNotInDocument` or a new error).

### 9. `atproto_key` ignores the method's `type`, which both the reference and indigo read, and its comment claims indigo's behaviour, which differs (pre-existing behaviour, new comment)

`crates/repo/src/keys.rs:313-326`.

Both references decode the key by `type`: `Multikey` as a multikey, and the
`EcdsaSecp256k1VerificationKey2019` and `EcdsaSecp256r1VerificationKey2019`
types as the raw key in base58btc; any other type gives no key. Solar
always parses a multikey. Indigo also skips methods whose `controller` is
not the document's DID; the reference does not. So for some documents the
two references disagree, and the comment "as the reference and indigo take
it" is not true of indigo.

Proof: `tests/repo-atproto_key_type.rs` (fails at both commits) and
`probes/atproto-key-compare.txt`, which runs the same documents through
`@atproto/identity` 0.5.28 `getKey`, through indigo's
`ParseIdentity(...).PublicKey()` (`probes/atproto-key-indigo/main.go`), and
through Solar:

```
                                        reference   indigo    Solar
A under another controller first, then B    A          B         A
A, legacy secp256k1 type, raw key           A          A         none
A as a multikey, typed JsonWebKey2020       none       none      A
```

The third row is the one that matters most: Solar's write check passes and
signs with A, and no relay can verify it.

Smallest fix: match on `type` as both references do, and say in the comment
that indigo also requires the controller to be the DID.

### 10. The server's own address is not recognised in `X-Forwarded-For` when it listens on `[::]` (minor)

`crates/server/src/serve.rs:480`: `Some(ip) == server` compares without
unmapping. On a dual-stack listener, IPv4 connections have local address
`::ffff:a.b.c.d`, while a proxy writes the plain `a.b.c.d`. A chain of two
proxies on the same host, the inner one reached through the host's public
address, then makes every client the server's own address, and findings 1
and 2 apply to all of them.

Proof: `probes/client-key-table.sh` cuts `is_local`, `forwarded_address`
and `client_key` out of serve.rs as they are and runs them;
`probes/client-key-table.txt`, last two lines:

```
"203.0.113.9, 192.0.2.2" -> address 203.0.113.9   server bound to 0.0.0.0
"203.0.113.9, 192.0.2.2" -> address 192.0.2.2     server bound to [::] (dual stack)
```

I could not run this end to end: the container has no IPv6.

Smallest fix: compare `ip.to_canonical()` with `server.to_canonical()`.

### 11. Notes on the proxy path, lower confidence

- A client can choose its key whenever the hop nearest the server does not
  write `X-Forwarded-For` (docker-proxy, rootless Docker or Podman port
  forwarding, stunnel, HAProxy in TCP mode) or the client is itself on a
  private network or Tailscale: the entry after the local ones is the
  client's own (client-key-table.txt, second line). In such a deployment
  honest clients that send no header have no key at all, so I found no way
  there to take an honest client's key; but see the next point.
- A connection whose key is `None` (no non-local entry, or an unparseable
  one such as `unknown`, an empty entry, a trailing comma or a zone id) is
  exempt from the per-address and group limits and from the crowded-group
  rule; only quiet displacement can move it. That is fail-open, and was so
  before this commit.
- `0.0.0.0`, `::` and `fec0::/10` count as public client addresses, and
  addresses under the NAT64 prefix `64:ff9b::/96` all fall in one /64, so
  every IPv4 client behind one translator is one address. I do not know of
  a PDS deployment that would see these.

## What I checked and found sound

- With a proxy that appends what it saw (nginx `$proxy_add_x_forwarded_for`,
  Caddy, HAProxy `option forwardfor`, Go's `ReverseProxy`), a public client
  cannot choose its key or take another's: the nearest entry is the
  proxy's, and what the client wrote further out is ignored
  (client-key-table.txt, first line).
- `respond.rs:925-932` joins every `X-Forwarded-For` header in order with
  commas, which is how separate header lines combine, and matches HAProxy
  adding its own line at the end.
- Entries with ports, bracketed IPv6 with port, IPv4-mapped addresses (as
  the client and as a local hop) and surrounding spaces parse as intended;
  a 16 KB header of local hops is walked to the client correctly (the
  header is capped by `max_head`, so the walk is bounded). The /24, /48 and
  /64 masks are right.
- The server's own address counts as local when it listens on an IPv4
  address (client-key-table.txt).
- The crowded-group rule cannot take a place from the newcomer's own group
  (`held >= mine + 2`), and two groups cannot trade a place. With
  `max_subscribers` below the group limit (3 against 4) and with the group
  limit below the address limit, the branches still give sensible
  answers. Limits of 1 work, with the ping-pong of finding 2. Keeping a
  newcomer out with every place taken now needs 16 distinct /24s or /48s
  each holding one place, against 16 /64s before, which is an improvement.
- `trim_events` deletes only from the front, so no gap opens in the middle;
  it removes at most 64 a commit (`(after - 1).min(limit)`); it never
  removes the event just appended; `AUTOINCREMENT` keeps numbers from being
  reused; and a reader that trimming overtakes gets `OutdatedCursor`
  (serve.rs sender, `seq > after + 1`, and the initial cursor check). With
  the clock behind, the old run goes only once the first event after it is
  three days old by the current clock, as the comment says; with a clock
  that was once ahead, three days after it was put right. I found no case
  where events a reader needs go without `OutdatedCursor`. The log can pass
  `MAX_EVENTS_KEPT` only by events appended outside commits (identity and
  account events), as before.
- `take_in` and `clear_unused_blobs` both put or remove the file under the
  write lock, so taking the same bytes in again cannot cross a cleanup.
- `still_named` on Unix compares device and inode, which catches
  `clear_stale` removing the file between create and lock. If all four
  attempts fail, the file is used anyway, but the later rename fails with
  `ENOENT` and the take-in returns an error, so nothing is lost (apart from
  the name collision in finding 4).
- On non-Unix `still_named` always says yes, so the check does nothing
  there and the race ends in a failed rename. Not tested: no Windows here.
  I also suspect `sync_dir`, which opens a directory with `File::open`,
  fails on Windows, which would make every take-in fail there; that is
  pre-existing and I am not sure of it.
- `atproto_key`'s first-match rule agrees with the reference's
  `findItemById` for the `#atproto` and `<did>#atproto` forms.

## Files

- `tests/server-group_neighbour_kicks_relay.rs` (finding 1)
- `tests/server-shared_address_churns.rs` (finding 2)
- `tests/store-cleanup_cut_short_loses_files.rs` (finding 3)
- `tests/store-scratch_name_truncates_another.rs` (finding 4)
- `tests/server-zero_limit_ignores_max.rs` (finding 6)
- `tests/store-trim_scans_far_ahead_run.rs` (finding 7)
- `tests/store-first_atproto_method_without_key.rs` (finding 8)
- `tests/repo-atproto_key_type.rs` (finding 9)
- `probes/scratch-collision-two-pid1.sh`, `.txt` (finding 4; needs root for `unshare --pid`)
- `probes/keepalive-behind-proxy.py`, `.txt` (finding 5; needs root for iptables)
- `probes/atproto-key-docs.mjs`, `atproto-key-docs.json`, `atproto-key-compare.mjs`,
  `atproto-key-indigo/`, `atproto-key-compare.sh`, `.txt` (finding 9)
- `probes/client-key-table.sh`, `.txt` (findings 10 and 11, and the checks above)
- `probes/run-tests.sh`, `run-tests-31de3cc.txt`, `run-tests-a946f79.txt` (all tests at both commits)

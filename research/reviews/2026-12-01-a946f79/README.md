> **Kept as the reviewer wrote it, 1 December 2026.** An independent
> reviewer was given one commit, a946f79, the fixes to the review of the
> step 3 fixes, and not the author's notes, and asked what was wrong with
> it. What was done about each finding is in
> [docs/server.md](../../../docs/server.md#what-a-review-of-the-last-fixes-found).
> The files in [`tests/`](tests) are copied into the crates, each as the part
> of its name after the crate.

# Review of a946f79

Scope: `git diff e913154 a946f79 -- crates tests/oracles`, reviewed at
a946f79 (checked out detached in a worktree; nothing committed). Line
numbers below are at a946f79.

Every test in `tests/` fails at a946f79. Each file is named
`<crate dir>-<name>.rs`; drop it into `crates/<crate dir>/tests/<name>.rs`
and run `cargo test -p solarpds-<crate dir> --test <name>`. The failure
output of each is in `probes/test-failures.txt`. Probes and their
transcripts are in `probes/`.

Severity is my judgement. Where a finding depends on how proxies behave,
the proxy behaviour is from memory and not checked here; I say so where it
matters.

## Findings, most serious first

### 1. Behind a second local hop, every firehose client is one address, and the firehose takes two subscribers in all

Where: `crates/server/src/respond.rs:925-931` (the last entry of the last
`X-Forwarded-For` header) and `crates/server/src/serve.rs:437-454`
(`client_key` believes that entry whenever the peer is local, whatever it
is).

What happens: the entry next to the server is the address of whoever
connected to the proxy. When that is itself a local hop, it is a local
address and the same for every client. Cases I believe are common (not
verified here): Caddy reached through `cloudflared` on the same machine;
Caddy in Docker with IPv6 clients arriving through `docker-proxy` as the
bridge gateway (172.17.0.1); Caddy configured with
`trusted_proxies private_ranges` behind another local hop, which appends the
hop. Every client then gets the key 127.0.0.1 (or 172.17.0.1), so with
`subscribers_per_address = 2` the third subscriber of any kind is refused
with "Too many firehose subscribers from one address", whatever places are
free. Any two clients, pinging or silent, keep every relay out: the cap is
checked before the quiet rule (finding 3), and the fair-share rule never
helps, since the newcomer's key already holds two. Before this commit the
same deployment had 8 places and the quiet rule, so this is a regression
for it.

The same rule (rightmost entry) has the same effect behind a CDN or load
balancer that the local proxy appends (Cloudflare edge addresses when the
PDS is proxied by Cloudflare, an AWS ALB's 10.x node addresses): clients are
grouped by CDN or balancer address, a handful for everyone. Skipping local
entries does not fix that case; a configured list of trusted proxies would.

A related point, no test: "local peer" is taken to mean "trusted proxy",
and local includes 10/8, 172.16/12, 192.168/16, 100.64/10 and fc00::/7.
Any host on the server's LAN, Docker network or tailnet (including nodes
shared in from other tailnets) that can reach the server's port directly
can name any address, including a relay's, and with two connections get
that relay refused. And a local peer with no usable `X-Forwarded-For` gets
key `None`, which `take` never limits (`serve.rs:488`) and counts as holding
nothing, so it can take a place from any address that holds two.

Proof: `tests/server-review5_local_hop_is_one_client.rs`. Three clients sent
as `"<client>, 127.0.0.1"`; the third is refused with 14 places free:

    client 192.0.2.3 refused after 2 others, with 14 places free:
    HTTP/1.1 503 Service Unavailable {"error":"ServiceUnavailable",
    "message":"Too many firehose subscribers from one address"}

Smallest fix: in `client_key`, walk the `X-Forwarded-For` entries from the
right (pass the whole value, not only the last entry) and take the first one
that parses and is not local; if all are local, return `None` (not told
apart), never a local address. Better still, also treat the server's own
address as local (`stream.local_addr()`), and take the set of trusted
proxies from configuration, defaulting to loopback only.

### 2. One IPv6 site still holds every place: the /64 key lets one home connection keep relays out

Where: `crates/server/src/serve.rs:444-452` (an IPv6 client counted by its
/64) with `serve.rs:487-513` (the cap per address and the fair-share rule).

What happens: home connections are commonly delegated a /56 (256 /64s) and
free tunnels a /48 (65,536). Each /64 is a separate key, so a client with a
/56 opens sixteen subscriptions from sixteen /64s, pings each more often
than `Limits::quiet`, and every place is held by an address with one place.
Nobody is quiet, and the fair-share rule needs an address with at least two
more places than the newcomer's, which none has. Every relay is refused for
as long as the pings go on, which is what
`review4_pinging_subscribers.rs` says a fix must prevent. The same takes
sixteen IPv4 addresses, which are cheap too, so no per-address rule closes
this fully; the /64 choice just makes it free for anyone with IPv6.

Proof: `tests/server-review5_one_site_many_prefixes.rs` (default limits,
quiet 2 s, sixteen pinging clients from `2001:db8:0:0::1` to
`2001:db8:0:f::1`):

    the relay was refused 21 times over 10.502760216s, five times the quiet
    limit, while sixteen pinging clients from one /56 held every place (16
    still connected)

Smallest fix: count IPv6 by a coarser prefix as well, for both the cap and
the fair-share rule: for example key by /56, or keep /64 for the cap of 2
and add a cap of 2 or 3 per /48. A /48 can be shared by many customers of
one host (I am not sure how often), so the coarser cap trades some false
sharing for this. Independently of addresses, keeping a few places for
subscribers that came with a cursor (relays reconnecting) would bound the
damage; that is a larger change.

### 3. An address's dead subscriptions count ahead of its live one

Where: `crates/server/src/serve.rs:487-490` (the cap per address is checked
before anything about quiet places) and `serve.rs:504-513` (the crowded
address gives up its newest place).

What happens: a subscription whose client vanished without a FIN (router
restart, address change, network cut) looks like a silent client. The reader
waits with no timeout and no TCP keepalive is set anywhere, so on an idle
store it lasts until something in front of the server closes it, or for
ever with nothing in front. A relay that reconnects then holds a dead place
and a live one, and:

- after two such drops the relay is refused "from one address" with places
  free, however long past `Limits::quiet` its dead places are, until they
  die; the quiet rule only ever runs when every place is taken;
- when every place is taken, a newcomer from any other address (or with no
  key) makes the crowded address give up its *newest* place, which after a
  reconnect is the live one. The relay that just pinged is cut off and the
  dead subscription keeps its place.

Proof: `tests/server-review5_dead_places_beat_live_ones.rs`, two tests:

    the relay was refused while its only places were two that had been
    quiet for longer than the quiet limit, and 14 were free: HTTP/1.1 503
    Service Unavailable {..."Too many firehose subscribers from one address"}

    the relay's live subscription, which had just pinged, was the one
    ended; its silent one keeps its place

How long a dead subscription lasts in practice depends on the proxy. My
understanding (not verified here): nginx closes a WebSocket whose upstream
sends nothing for `proxy_read_timeout` (60 s), but not while events flow;
Caddy's Go listener uses TCP keepalive and notices in a few minutes. So with
a proxy this is minutes of lockout, without one it can be days on a quiet
PDS.

Smallest fix: when the newcomer's address is at its cap, give it the place
of that address's quietest subscription instead of refusing (it is most
likely the same client reconnecting, and it only costs that address); and in
the fair-share rule, take the crowded address's least recently heard place,
not its newest. Setting TCP keepalive on subscriber sockets would also bound
how long a dead one lasts.

### 4. Two events stamped while the clock was ahead stop trimming by age, as one did before

Where: `crates/store/src/write.rs:261-268` (`trim_events`, the lone rule).

What happens: an event more than the keep period ahead of now counts as old
only if the event after it is not also that far ahead. Two in a row (two
`identity` runs while the clock was wrong, or `identity` and
`create-account`) are not lone, so trimming stops at the first of them,
exactly the review4 scenario with one more event. The log then grows by
every event until `MAX_EVENTS_KEPT` (20,000, roughly 80 MB at the commit's
own 4 KB estimate) stops it. Bounded, so not a disaster, but the lone rule
covers only the one-event case and the keep period is lost.

Proof: `tests/store-review5_two_events_ahead.rs`, review4's test with a
second `set_identity` a minute after the first:

    502 events kept (seq 4 to 505) after ten days of 50 writes a day, where
    three days' worth is about 150

Simply allowing runs longer than one would be wrong: a clock that is behind
now also leaves a run of far-ahead events (the real ones) followed by events
near now (its own), and the two cannot be told apart by their stamps. The
lone rule already has that flaw for one event: with the clock behind now,
a single real event at the front followed by one of the wrong clock's is
trimmed at once, young as it is (readers are told; rare).

Smallest fix I can see that handles both: count a run of far-ahead events
at the front as old only when the first event after the run (within the 65
rows already read) is itself older than the cutoff. If the clock was once
ahead, that happens three days after the clock was put right, and the run
goes with the events after it. If the clock is behind now, it happens only
once the wrong clock has run for three days, by which time the real events
before its run are more than three days old in fact. A run longer than 64
is left to the cap. I have not tested this fix.

### 5. A cleanup that loses the write lock between rows and files leaves the files for ever

Where: `crates/store/src/blob.rs:544-563` (`clear_unused_blobs`, the
per-file transactions after the rows are committed).

What happens: the rows go in one transaction, which commits; then each file
is removed in its own `BEGIN IMMEDIATE`. If another process takes the write
lock in the gap and holds it past the 5 s busy timeout (an import does),
the `?` returns an error with the rows gone and the files still there.
Every later cleanup starts from the rows, so nothing finds those files
again. `Store::open` ignores the error. Before this commit the files were
removed straight after the commit with no lock, so only a crash in between
could strand one. The window is short, so this is rare.

Proof: `tests/store-review5_cleanup_strands_files.rs`. A second connection
waits for the rows to go and then takes the write lock for 6 s; it reliably
wins the first gap (three runs out of three):

    5000 blob files are left with no row, so no cleanup will ever find them
    (first cleanup: Err(...DatabaseBusy... "database is locked"); the other
    connection won the lock: true; second cleanup: Ok(0); and the store was
    opened again)

Smallest fix: on a failed `BEGIN IMMEDIATE` in the second loop, skip that
file (`continue`) rather than return, and add a sweep that removes blob
files with no row (checked under the write lock, as now) so that a file
stranded by a crash or an error is found later. Or remove the files inside
the first transaction after the deletes, under the same lock, and accept a
row with no file only on a crash between file removal and commit (which the
design wants to avoid, so the sweep is the better fit).

### 6. A scratch file can be removed in the moment between its creation and its lock

Where: `crates/store/src/blob.rs:383-386` (`File::create`, then
`file.lock()`) against `blob.rs:182-185` (`clear_stale` removes any
`.incoming-` file it can lock).

What happens: another process opening the store between the two calls finds
the new scratch file unlocked, removes it, and the upload then writes into
an unlinked file and fails at the rename with "No such file or directory".
Nothing is lost but the upload; the window is microseconds.

Proof: `probes/scratch-lock-window.sh` with `probes/slow_flock.c`, an
`LD_PRELOAD` shim that only delays the blocking `flock` by a second to make
the window hittable. Transcript `probes/scratch-lock-window.txt`:

    == upload, and another command opening the store while the scratch file is not yet locked
    .incoming-17985-0
    after 'solarpds accounts':
    (scratch file removed)
    solarpds: picture2.png: file: No such file or directory (os error 2)
    solarpds: 1 of 1 files were not taken
    upload exit 1

Smallest fix: after locking, check that the path still names the locked
file (compare `metadata()` of the handle and of the path by device and
inode) and start again with a new name if not; or have `clear_stale` also
skip files modified in the last minute.

### 7. `atproto_key` passes over an `#atproto` method it cannot read and takes a later one

Where: `crates/repo/src/keys.rs:313-326` (`find_map` over the methods).

What happens: the reference (`@atproto/common-web` `findItemById`) and
indigo (`identity.ParseIdentity`) take the first method whose id names
`#atproto`; if it has no key or one that does not parse, the document has
no usable signing key and relays cannot verify the account's commits.
`atproto_key` skips such a method and returns the next one, so
`Store::write`'s check, there to refuse commits relays would refuse, passes
them. Only reachable with an odd `did:web` document (PLC documents have one
`#atproto` method). It also ignores the method's `type`, which the reference
and indigo check; I did not build a test for that part.

Proof: `tests/repo-review5_atproto_key_first_match.rs` (returns our key for
both documents). The reference and indigo on the same documents,
`probes/atproto-key-reference.txt` and `probes/indigo-key.txt`:

    first #atproto has no key:       reference getKey -> undefined;
                                     indigo PublicKey() -> error
    first #atproto key unreadable:   reference getKey -> throws;
                                     indigo PublicKey() -> error

Smallest fix: `find` the first method whose id matches, then parse its key
and return `None` if it has none or it does not parse.

## What I checked and found sound

- `X-Forwarded-For` from a public peer is ignored, so a client reached
  directly cannot choose its key. IPv4-mapped peers and values are taken as
  IPv4. More than 64 header lines is refused, not truncated, so a client
  cannot push the proxy's own header out of view. Proxies that append
  (nginx `$proxy_add_x_forwarded_for`, HAProxy `option forwardfor`, Go's
  ReverseProxy, Caddy, Apache, which merges duplicates) leave a last entry
  the client cannot choose, with several headers or malformed client values.
  Values with a port (`1.2.3.4:5678`, as IIS ARR and some Azure front ends
  write, from memory), brackets or `unknown` do not parse and give `None`,
  which turns the limit off for that client; for a proxy that always writes
  ports the limit never applies. Low; accepting `ip:port` and `[v6]:port`
  would cover it.
- The fair-share rule does not oscillate: with the margin of two, the
  address that gave up a place and the newcomer each need someone with more
  than they have, and nobody does. Starvation is findings 2 and 3.
- `OutdatedCursor` on a jump: no false alarm found. Event numbers are
  `AUTOINCREMENT`, assigned only in transactions that commit or roll back
  whole; trimming only ever deletes a prefix and never the newest event
  (the newest is stamped at or after `now`, and the cap stops 20,000 short of
  it). A subscriber with no cursor starts at the newest; a cursor below zero
  is clamped to 0 in `respond.rs`, so an empty log cannot set it off;
  `FutureCursor` returns before the sender starts. A subscriber that
  trimming overtakes between subscribing and its first batch is told twice,
  correctly. The trimmed-under-reader test passes.
- Trimming cost per commit is bounded: one 65-row read in `seq` order, one
  `max(seq)`, one delete of at most 64 rows (numbers are contiguous). The
  cap holds through `write`. `set_identity` and `create_account` append
  without trimming, so only those CLI commands can take the log past the
  cap, by their own events. (I believe a delete of large frames has SQLite
  read their overflow pages, so the cost per commit scales with frame size,
  as it did before this commit.)
- `append_event` with `CARRY_MICROS`: times carry only within five minutes
  ahead, so one far-ahead event no longer stamps the rest; times may now go
  backwards after a larger step back, which nothing relies on (trimming
  copes, it only stops early).
- Blob locks: no deadlock. `take_in` holds a flock on its own new scratch
  file and then waits for SQLite with the 5 s busy timeout; nobody waits on
  a flock another process holds (`clear_stale` uses `try_lock`) and the
  cleanup takes no flock. The cleanup's check-and-remove runs under the
  write lock, as `take_in`'s rename and insert do, so a blob taken in again
  between the two cleanup steps keeps its file. A crash after the rename and
  before the commit leaves a file with no row, which the design accepts (and
  finding 5's sweep would also clear). Locks go with the process, so a
  scratch file is only kept while its process lives (or is stopped).
- `announce` with a non-blocking socket drops the byte when the queue is
  full, which is right; the review4 test passes.
- `listen_for_news`: the probe tells a live listener from a stale socket.
  Two small gaps, no test: a server that finds another listening never takes
  the socket over when that one stops, so after an overlapping restart its
  subscribers hear of other processes' writes only on their next ping; and
  two servers starting at once can both see a stale socket, and the second
  `remove_file` unlinks the first one's fresh socket.
- `check_private` in `write` matches `create_account` and
  `set_signing_key`. It refuses stores on file systems without Unix modes
  (vfat, exfat, some bind mounts), but such a store could not get a key
  anyway.
- The rest of the workspace suite passes at a946f79: with the seven tests
  here added, 281 pass and only those seven fail
  (`probes/test-failures.txt`, full log `probes/workspace-run.log`).

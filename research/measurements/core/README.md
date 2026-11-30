# core measurements

The raw output behind the numbers in [`docs/core.md`](../../../docs/core.md).
Run on 30 November 2026 on an x86-64 Linux container (4 virtual CPUs, 16 GB of
memory), with other work running on the same machine. None of it ran on ARM,
and none of it measures power.

| file | what it is |
| --- | --- |
| `results/atproto.com.txt`, `results/bsky.app.txt`, `results/pfrazee.com.txt` | `repocheck <export> --key <key> --rebuild --bench 1000` for three public accounts on Bluesky's hosts, fetched the same day |
| `results/cocoon.hailey.at.txt`, `results/pds.futur.blue.txt`, `results/blacksky.app.txt`, `results/monolith.chadtmiller.com.txt` | `repocheck <export> --key <key> --rebuild` for one public account on each of four servers that are not Bluesky's, fetched the same day. Their health endpoints answered `cocoon ec9eb18`, `pegasus 1cb3fc2-dirty`, `1.14.21` and `0.10.0`; what the last two run is not confirmed |
| `results/store.txt` | `tools/measure-store.py` on the same seven exports: each imported into a fresh store with the `solarpds` command and exported again. See [`docs/store.md`](../../../docs/store.md) |
| `results/budget.txt` | `tools/budget.py`, which uses a made-up 20,001-record repo |

To repeat a run:

```sh
cargo build --release -p solarpds-repocheck
curl -o repo.car "https://<pds host>/xrpc/com.atproto.sync.getRepo?did=<did>"
target/release/repocheck repo.car --key <publicKeyMultibase from the DID document> --rebuild --bench 1000
```

The exports themselves are not in the repo.

What to keep in mind when reading the results:

- **The counts are exact and repeatable.** Blocks read, nodes and bytes
  written, allocations and peak heap come from counters in the tool, a
  counting allocator among them. They do not depend on the machine. The same
  export gives the same numbers every time.
- **The times are not.** They are from one run each on a shared x86-64
  machine. Use them for orders of magnitude and nothing finer.
- **"Blocks read" counts reads that reach the store.** Nodes a commit has
  just created are read back from memory during the reverse check and are not
  counted.
- **A commit here is tree work only.** No signature, no SQLite, no record
  encoding. Signing is timed separately, on the bottom line of each file.
- **Seven accounts are not a sample.** The first three were chosen because
  they are public, official or well known, and span two orders of magnitude
  in size. The other four belong to people who run their own PDS software in
  public, and were chosen for the server, not the account.
- **Peak heap for the walk is the walk alone.** The tool holds the whole
  export in memory, as a tool can. The figure is how far the heap rose above
  that while the tree was walked with a visitor that keeps nothing.

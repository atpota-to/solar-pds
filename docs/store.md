# the store: repos on disk

> **Status, 30 November 2026.** The first part of step 2 of the
> [build plan](build-plan.md). A repo export can be imported into a SQLite
> file, read back record by record, and exported again, with memory use that
> does not grow with the repo. There is no server on top of it yet, and no
> write path: a stored repo cannot be changed. Nothing here has run on ARM or
> on an SD card, and those are the conditions it is meant for.

## what is there

| | |
| --- | --- |
| [`crates/store`](../crates/store) | The SQLite file: its tables, importing a repo, exporting one, and reading records and tree nodes from it |
| [`crates/cli`](../crates/cli) | The `solarpds` command, which for now has `import`, `export`, `accounts` and `record`, which prints one record as JSON the way `getRecord` answers |
| `CarStream` in [`crates/repo`](../crates/repo) | A CAR reader that takes its input in pieces, so a file never has to be in memory whole |
| [`tools/measure-store.py`](../tools/measure-store.py) | Imports and exports real repos and reports what each step cost |

The tables follow the build plan, and so far there are three:

| table | holds | key |
| --- | --- | --- |
| `account` | the DID, the signed commit, the revision, the tree's root | a small number per account |
| `record` | each record whole, with its CID | account, collection, record key |
| `node` | each tree node | account, CID |

Reading or listing records uses the `record` table alone and never touches
the tree. An export is the commit and two table scans.

## how an import works

A repo arrives as a CAR file: a commit, tree nodes and records, in any order,
possibly with blocks that belong to nothing. Until the tree has been walked
from the commit, nothing says which block is a node, which is a record, or
what path a record sits at.

1. **Park every block.** The input is read in 64 KiB pieces. Each block is
   checked against its hash and written to a scratch database next to the
   store. The scratch file has no journal, so this is one cheap write per
   block, and it is a file, so a large repo costs disk and not memory.
2. **Check the commit.** It must decode strictly. If the caller gave a DID, a
   signing key or a latest allowed revision, each is checked.
3. **Walk the tree, in one transaction.** The strict walk from the core reads
   nodes from the scratch file. Each node goes into `node`. For each key the
   path must be valid, the record must be there, and the record must pass the
   strict decoder; then it goes into `record`. Because the walk is in key
   order, records are appended to their table and each page is written once.
4. **Commit, and throw the scratch file away.** Blocks the walk never reached
   are dropped with it.

If any check fails, the transaction is rolled back and the store is exactly
as it was. An import cut short by a power failure leaves a scratch file, which
is removed the next time the store is opened.

The commit is kept as it came, signed by whoever signed it. That is right for
serving a copy of a repo. Moving an account onto the box will also need a new
commit signed with the box's key, which is step 5.

## how it is checked

- **Round trips on made-up repos.** A repo goes in and comes out with the
  same commit and exactly the same set of blocks, and going round a second
  time changes nothing.
- **Block order does not matter.** Shuffled, with duplicates, with stray
  blocks: the same repo is stored, and the strays do not come back out.
- **A refused import leaves nothing.** A changed block, a missing record, a
  missing node, a missing commit, a truncated file, a root that is not a
  commit, the wrong account, the wrong key, a revision too far ahead, a bad
  path, a record that is not canonical, a tree that breaks a structural rule.
  After each one the store has no rows and no scratch file, and a good import
  still works afterwards.
- **Two accounts with the same contents.** Every node and record is identical
  between them. Both are stored and both export correctly, which is the case
  that requires the account in the key of `node`.
- **The streaming reader agrees with the in-memory one.** However the input
  is cut, the same blocks come out, and on 30,000 corrupted files the two
  readers accept and refuse the same ones.
- **Seven real repos.** Each was imported with its DID and signing key
  checked, exported, and the export put through `repocheck`. All seven come
  back as the same repo: same commit, same records, nothing left over.

## what it costs

From `tools/measure-store.py` on the seven real exports, on an x86-64 Linux
container. Peak memory is the whole process as the kernel counted it: our
code, SQLite and its cache, the C library.

| export from | records | file | import peak | written during import | store size | export peak |
| --- | --- | --- | --- | --- | --- | --- |
| atproto.com | 1,906 | 0.8 MiB | 7.0 MiB | 4.8 MiB | 1.5 MiB | 4.5 MiB |
| blacksky.app | 4,357 | 2.2 MiB | 7.9 MiB | 9.5 MiB | 3.1 MiB | 5.7 MiB |
| bsky.app | 13,040 | 4.7 MiB | 8.0 MiB | 20.6 MiB | 7.0 MiB | 5.5 MiB |
| monolith.chadtmiller.com | 27,659 | 21.4 MiB | 9.3 MiB | 97.5 MiB | 33.5 MiB | 5.9 MiB |
| pds.futur.blue | 114,218 | 40.3 MiB | 10.0 MiB | 171.6 MiB | 56.6 MiB | 5.9 MiB |
| cocoon.hailey.at | 180,594 | 65.0 MiB | 10.4 MiB | 276.8 MiB | 91.0 MiB | 6.1 MiB |
| pfrazee.com | 220,262 | 80.6 MiB | 9.8 MiB | 355.9 MiB | 111.9 MiB | 5.5 MiB |

**Memory is flat.** A hundred times the data took less than half as much
memory again to import, and export stays between 4.5 and 6.1 MiB whatever
the size. The build plan's
target is a 64 MiB peak for the heaviest job. On this platform the heaviest
job so far peaks at about 10. The Pi will give different numbers, and SQLite's
cache is set to 2 MiB here, which is a setting and not a law.

**Disk is not cheap.** Two numbers in that table are worse than hoped:

- *The store is 1.4 to 1.6 times the size of the export*, and 1.8 for the
  smallest. For the largest repo, SQLite's own accounting says where it
  goes. The record table is 81.6 MiB for 53.6 MiB of records: each row
  carries 83 bytes of collection name, record key, CID, revision and row
  header, on records that average 243 bytes, and 12% of its pages are
  unused. The node table is 30.2 MiB for 16.9 MiB of nodes, with a third of
  its pages unused, because rows keyed by a hash land all over the table.
- *An import writes about 4.4 times the size of the export.* Once into the
  scratch file, once into the write-ahead log, once more when the log is
  folded into the database, and the database is larger than the export to
  begin with. For the largest repo that is 356 MiB sent to storage. On an SD
  card this is the number that decides how long an import takes and what it
  wears.

Neither is a correctness problem, and an import is a rare, heavy job that the
plan already says should wait for spare power. Both have ceilings in
`budgets.toml` so they cannot get worse unnoticed, and the ways to bring them
down are listed below.

**Time,** for orientation only: the largest import took 5.6 seconds here and
its export 0.2.

## what building it turned up

- **Measuring memory from outside gave the wrong answer.** The first version
  of the measuring script asked the kernel for each command's peak memory
  after it exited. Every run came back as 13.9 MiB, from the smallest repo to
  the largest. That figure was the script's own memory at the moment it
  started the command, which the kernel counts towards the child. The
  `solarpds` command now reads its own peak from the kernel as it exits, when
  asked to.
- **Insert order matters more than insert count.** Records are inserted in
  key order because the tree walk yields them that way. Inserting them in the
  order they arrive would scatter writes across the table, and with a 2 MiB
  cache the same pages would be written to the log many times over.
- **SQLite's statement cache is worth its two crates.** Without it every
  lookup of a tree node would parse its SQL again. With it, storage brings
  the dependency count from 27 to 36.

## what is not done, and what is not known

- **No writes.** A stored repo cannot be changed. The commit transaction,
  where new nodes and records go in and replaced ones come out with one sync,
  is step 3, and it is where the plan's durability targets get tested.
- **No blobs.** A CAR file does not carry them. The tables for them are not
  there yet.
- **Nothing on an SD card.** How long a sync takes there, and what 356 MiB of
  writes costs in time and wear, is unknown until the hardware is on the
  bench.
- **Ways to use less disk, none tried.** Importing into an empty store could
  skip the log entirely, which is the common case for a box with one
  account. Storing each collection name once, and working out a record's CID
  from its bytes when asked, would take about 50 of the 83 bytes off each
  record row. Rebuilding the node table in key order after an import would
  fill its pages.
- **SQLite is built with everything on.** The bundled build includes
  full-text search, JSON and other features the store never uses. The
  `solarpds` binary is 1.6 MB on x86-64 as a result. Trimming it is a build
  setting, not yet set.
- **One connection.** The plan calls for a second, read-only connection so a
  long export never holds up a write. With no writes yet there is nothing to
  hold up.
- **The per-row revision is stored but not used.** It is there for exports
  "since" a revision, which nothing asks for yet.
- **Not read by a person, and not yet by a second assistant either.** The
  core was reviewed independently. The store has not been.

## running it

```sh
cargo build --release -p solarpds
target/release/solarpds import store.db repo.car --did <did> --key <publicKeyMultibase>
target/release/solarpds accounts store.db
target/release/solarpds record store.db <did> app.bsky.actor.profile self
target/release/solarpds export store.db <did> out.car
```

To measure:

```sh
tools/measure-store.py repo.car <publicKeyMultibase>
```

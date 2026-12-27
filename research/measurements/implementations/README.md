# implementations: lines, dependencies and shipped size

How big Solar PDS is next to the other PDS implementations, counted three
ways: lines of code, third-party dependencies, and the size of what gets
shipped. One script does the counting, with the same rules for every project.

Measured on 30 November 2026 on an x86-64 Linux container (Ubuntu 24.04, 4
virtual CPUs, 16 GB of memory), with other builds running on the same machine.
The last build ended a few minutes after midnight. Our own rows were counted
again on 1 December, after the server was added. Nothing here ran on ARM and
nothing measures memory or power.

**Ours is unfinished.** It has the repo engine, a SQLite store, CAR import and
export, a command line, and a server for the calls that need no signing in.
It cannot write over HTTP, and has no auth, no OAuth, no blobs and no
firehose. Every other project in the tables is a working server. The only
row where the two sides hold roughly the same thing is "Repo engine alone".
So the fair reading of our totals is "this much so far", not "this much
instead of".

| file | what it is |
| --- | --- |
| [`tools/compare-implementations.py`](../../../tools/compare-implementations.py) | the script |
| `sources.toml` | the 19 sources: URL, pinned commit, licence, which directories are the server, the libraries and the tests, how to count dependencies, how to build |
| `results/lines.tsv` | cloc's counts for every source, by kind, component and language |
| `results/deps.tsv` | one row per dependency count, with what was counted and the command |
| `results/sizes.tsv` | one row per size: built here, read from disk here, measured separately and entered by hand, or quoted from a project's docs |
| `results/commits.tsv` | the commit and commit date of every checkout |
| `results/tables.md` | the tables below, as the script printed them |
| `results/raw/cloc/` | cloc's by-language report for each checkout |
| `results/raw/deps/` | the package names behind each count (not kept for the three AGPL sources) |
| `results/raw/build/` | the last 30 lines of each build log |
| `results/raw/classified/` | files the script called generated because of a marker in their first lines |
| `results/raw/tools.txt` | tool versions |

To repeat it:

```sh
tools/compare-implementations.py                # lines and dependencies, about 5 minutes
tools/compare-implementations.py --build all    # the builds, about 34 minutes here
tools/compare-implementations.py --table        # print the tables again from results/
```

It needs Python 3.11 or later with PyYAML, git, cloc, cargo, Go, pnpm, npm and
pip. Checkouts go to `/home/user/pds-compare` unless `--cache` says otherwise.
It installs nothing on the machine: the package installs it measures go into
the checkout or a temporary directory and are deleted afterwards. Do not run
`python3 -m py_compile` on the script in place: the `__pycache__` directory that leaves in `tools/` matches the
workspace's `tools/*` member pattern and cargo stops working until it is
removed. Set `PYTHONPYCACHEPREFIX` to a directory elsewhere.

## Summary

Lines are code lines; a figure in brackets has inline tests cut out. Dependencies are the first count listed for each source in deps.tsv, and the size is the first row in sizes.tsv. The sections below have the rest and say what each figure includes.

| | licence | language | server | first-party libraries | third-party dependencies | binary or install size | what it can do |
| --- | --- | --- | ---: | ---: | --- | --- | --- |
| Solar PDS (ours, unfinished) | MIT or Apache-2.0 | Rust | 2,666 (2,584) | 3,381 (3,160) | 37 crates | 1.73 MB binary, x86-64 (measured here, not built by this script) | Repo engine (tree, commits, signatures, CAR), a SQLite store, CAR import and export, a command line, and a server for the calls that need no signing in. No writes over HTTP, auth, OAuth, blobs or firehose yet |
| reference PDS | MIT or Apache-2.0 | TypeScript on Node | 27,291 | 44,110 | 294 packages | 139.67 MB of installed dependencies, runtime not included (built here) | Full PDS: Sync 1.1 firehose, app passwords, OAuth server, email 2FA, migration, lexicon validation, read-after-write, Spaces key rollout |
| rsky-pds | Apache-2.0 | Rust | 61,401 (45,655) | 30,697 (16,302) | 467 crates | 121.93 MB binary, 93.74 MB stripped, x86-64 (built here) | Full PDS: Sync 1.1, app passwords, OAuth, migration, read-after-write, Spaces. Record validation is type and blob limits only |
| atproto-crates PDS | MIT | Rust | 121,243 (81,791) | 68,626 (38,853) | 287 crates | 57.57 MB binary, 44.37 MB stripped, x86-64 (built here) | Full PDS: Sync 1.1, app passwords, OAuth, passkeys, migration with a wizard, full record validation, Spaces. No read-after-write |
| vlpds | MIT | Rust | 94,234 (77,829) | 14,647 (10,724) | 361 crates | 82.36 MB binary, 63.58 MB stripped, x86-64 (built here) | Full PDS on an object-store bucket, clustered: Sync 1.1, scoped app passwords, OAuth, TOTP, email codes and passkeys, migration, read-after-write, Spaces behind a flag (features from its docs) |
| rustproto | MIT | Rust | 32,646 (27,973) |  | 203 crates | 16.78 MB binary, 12.75 MB stripped, x86-64 (built here) | PDS with Sync 1.1, OAuth, passkeys and Spaces; migration is activate and deactivate only. One crate that also holds command-line tools |
| Cocoon | MIT | Go | 23,993 |  | 124 modules | 53.29 MB binary, 38.14 MB stripped, x86-64 (built here) | Full PDS: Sync 1.1, OAuth, email codes, TOTP and YubiKey, migration, Spaces. No app passwords, no record validation, no read-after-write |
| zds | MIT | Zig | 39,005 (32,495) | 17,992 (10,695) | 5 direct only | not built here; 13.60 MB (zds binary in its container image; their docs) | Full PDS: Sync 1.1, app passwords, OAuth, passkeys, migration, Spaces behind a flag; validation for about 20 record types. No read-after-write |
| pegasus | MPL-2.0 | OCaml | 14,101 | 8,348 | 45 direct only | not built here: needs OCaml 5.4.1 and dune 3.23 or later; Ubuntu 24.04 offers OCaml 4.14.1 and dune 3.14 | PDS with OAuth, passkeys and TOTP, migration. No app passwords, no Spaces. Sync 1.1 behaviour not read |
| Cirrus | MIT | TypeScript on Cloudflare Workers | 8,884 | 8,326 | 148 packages | not measured: runs only on Cloudflare Workers; there is no binary or install to weigh, and no one-command bundle step was found in the manifests | Single-account PDS on Cloudflare Workers: Sync 1.1, app passwords, OAuth, passkeys, migration, 19 bundled schemas, Spaces behind a flag |
| pds.js | MIT | JavaScript on Node, Deno or Workers | 15,933 | 4,799 | 45 packages | 96.21 MB of installed dependencies, runtime not included (built here) | Single-account PDS: Sync 1.1, app passwords, OAuth, passkeys, migration, record validation, Spaces as an optional package |
| Alteran | MIT | TypeScript on Cloudflare Workers | 15,718 |  | 402 packages | not measured: runs only on Cloudflare Workers | Single-account PDS on Cloudflare Workers: app passwords, OAuth. Sync 1.1 only partly; migration described but not in code |
| micropod | Apache-2.0 | JavaScript on Node | 4,727 |  | 155 packages, resolved today | 56.58 MB of installed dependencies, runtime not included (built here) | Single-account PDS with OAuth. No Sync 1.1 fields, no app passwords, no migration, no record validation |
| arroba | CC0-1.0 | Python library | 3,525 | 786 | 41 distributions | 61.57 MB of installed dependencies, runtime not included (built here) | A library an app embeds, not a server on its own: repo, tree, Sync 1.1 firehose, XRPC handlers, import. No OAuth server, no app passwords |
| millipds (archived) | MIT | Python | 2,736 | 2,286 | 25 distributions | 38.67 MB of installed dependencies, runtime not included (built here) | Small PDS: Sync 1.1 firehose except #sync, an OAuth stub. No app passwords, no migration, no record validation |
| picopds (archived) | MIT | Python | 1,104 |  | 22 distributions | 28.87 MB of installed dependencies, runtime not included (built here) | One hard-coded account: repo, basic XRPC and a firehose without Sync 1.1 fields |
| Tranquil | AGPL-3.0-or-later | Rust | whole repository, counted without opening files: 235,934 | not separable | 911 lockfile entries | not built: never built here (licence rule). No binary size or memory figure was found in its README or docs | From its docs, as in the earlier report: full PDS with scoped app passwords, OAuth, passkeys and TOTP, migration with a web migrator; Postgres by default |
| MetalBear | AGPL-3.0 | C23 | whole repository, counted without opening files: 71,052 | not separable | not counted: no lockfile in the top directory | 0.08 MB (binary; their docs) | From its docs, as in the earlier report: PDS with app passwords, OAuth, TOTP and a passkey module, migration out and partly in; no Spaces |
| ezpds | AGPL-3.0-only | Rust | whole repository, counted without opening files: 246,355 | not separable | 907 lockfile entries | not built: never built here (licence rule). No binary size was found in its README or top-level docs | From its docs, as in the earlier report: full PDS with app passwords, OAuth, device-key sessions, migration, read-after-write, Spaces |

Read the columns with these in mind:

- "server" and "first-party libraries" are split by directory, and projects
  draw that line in different places. The sum of the two is the fairer figure.
- The dependency counts are not one unit. Rust rows count crates in the
  shipped build for 64-bit ARM Linux; Node rows count packages a production
  install puts on x86-64 Linux; "direct only" rows do not follow dependencies
  of dependencies; "lockfile entries" is everything a lockfile names. Compare
  within a unit.
- The sizes are not one thing either. A Rust or Go row is one binary. A Node
  or Python row is the installed dependencies only: the language runtime
  (124 MB for the Node binary here, 31 MB plus a 12 MB standard library for
  Python) and the project's own source come on top.

## What was measured, and how

### Lines of code

`cloc` 1.98, run as `cloc --vcs=git --json --timeout=600` in each checkout, so
it counts the files git tracks at the pinned commit and nothing a build left
behind. A "code line" is what cloc calls code: not blank, not a comment. Doc
comments are comments.

cloc's default time limit per file is the file's length in lines divided by
1,000, in seconds. When a file runs over, cloc reports all of it as comment
and none as code. On this machine that happened to a handful of files and
changed with the load, so the limit is 600 seconds for every source. No file
reached it.

Each file lands in exactly one bucket, decided from its path (and, for the
generated marker, its first ten lines):

1. **vendored**: under `vendor/`, `vendored/`, `third_party/`, `third-party/`
   or `node_modules/`, or named in `sources.toml` (the `stb_*.h` headers in
   zds, our `tests/vectors`). Left out of everything.
2. **tests**: under a directory named `test`, `tests`, `__tests__`,
   `testdata`, `test_data`, `test-data`, `testing`, `test-vectors`,
   `fixtures`, `__fixtures__`, `e2e`, `benches`, `bench`, `benchmarks`, `fuzz`,
   `pbt`, `__snapshots__` or `__mocks__`; or named `*.test.*`, `*_test.*`,
   `*-test.*`, `*.spec.*`, `*_tests.*`, `*.bench.*`, `test_*.py` (and the same
   for a few other languages), `tests.rs`, `conftest.py` and similar. So
   benchmarks, fuzz targets and fixtures count as tests. A test only counts
   for a project if it sits inside one of the server's or libraries' package
   directories, or in a directory `sources.toml` lists as tests.
3. **generated**: under `generated/`, named `*.gen.*`, `*.generated.*`,
   `*.pb.*`, `*_gen.*`, a lockfile, named in `sources.toml` (rsky's
   `src/lexicon/`, pegasus's `lexicons/`), or with a marker such as
   `@generated`, `DO NOT EDIT` or "generated by" in its first ten lines. Two
   files were caught by the marker; `results/raw/classified/` names them.
4. **server**, **first-party libraries**, **web UI** or **tool**: inside a
   source directory that `sources.toml` lists for that component.
5. **unassigned**: everything else: other programs in a monorepo, docs,
   scripts, examples. In `lines.tsv`, and in the tables only as part of the
   whole-repository figure.

Languages that are data, documentation or build configuration are counted but
kept out of every figure called code: JSON, YAML, TOML, XML, SVG, CSV,
Markdown, plain text, PO files, Dockerfiles, make, CMake, Nix, shell and a
few like them (`DATA_LANGUAGES` in the script has the list). HTML, CSS, SQL
and template languages count as code.

Which directories are the server and which are its libraries was decided from
directory names and manifests, not from reading the code:

- **reference**: `packages/pds/src`, `services/pds`, and `service/` of the
  distribution wrapper (bluesky-social/pds). Its production dependencies
  reach 43 other workspace packages, found by walking `pnpm-lock.yaml`: 42
  are counted as libraries and `oauth-provider-ui` as the web UI.
- **rsky**, **atproto-crates**: the PDS crate, and the workspace crates
  `cargo tree` shows it depends on.
- **vlpds**: `src/`; libraries are `vlatproto` and five crates of `vlsync`,
  the same author's repositories that `Cargo.toml` pins by commit. The fork
  of SlateDB they build on is counted as third-party.
- **rustproto**: one crate. `src/cli` is counted as a tool, the rest as the
  server, although the crate is also published as a library.
- **Cocoon**: every Go package in the repo. It builds on Bluesky's `indigo`,
  which is third-party here.
- **zds**: `src/`; the library is `zat`, the same author's repository, at the
  release tag zds pins. Forks of other people's Zig libraries under the same
  account are third-party.
- **pegasus**: `pegasus/lib` and `bin`; libraries are `mist`, `ipld`,
  `kleidos`, `hermes`, `hermes_ppx` and `hermes-cli`.
- **Cirrus**: `packages/pds/src` without `src/cli` (the set-up command line,
  7,800 lines, counted as a tool); libraries are `oauth-provider` and
  `spaces`.
- **pds.js**: the packages its container image is made of: `core`, `node`,
  `storage-sqlite`, `blobs-fs`, `lexicon-resolver` and `docker/`; `spaces` as
  a library. Five optional extension packages that the same install links in
  as peers (`drive`, `git`, `npm`, `oci`, `sites`) are left unassigned.
- **arroba**, **millipds**: the package itself; libraries are same-author
  repositories it installs from PyPI (`lexrpc`; `atmst` and `cbrrr`), at
  their latest commit.
- **ours**: the core is `crates/syntax`, `drisl`, `mst` and `repo` (`src`
  only) and goes in the libraries column. The server column is
  `crates/store/src` and `crates/cli/src`, plus `crates/http/src` and
  `crates/server/src`, which appeared while the count was being made;
  `lines.tsv` keeps the two pairs apart. Tests are every `tests/` directory
  plus `tools/testkit`. The working tree was changing and had uncommitted
  changes when it was counted, so these figures will not match a later run.

**Inline tests.** Rust and Zig keep unit tests in the same files as the code.
The figure in brackets cuts them out with two heuristics. Rust: everything
from the first line that starts with `#[cfg(test)]` to the end of that file.
Zig: every block from a line starting with `test` and ending in `{` to the
next line that is only `}`. Both can be wrong: the Rust rule drops real code
that follows a test module and keeps tests that are indented or gated some
other way. Other languages have no such figure.

**Tranquil, MetalBear and ezpds are AGPL** and this project does not read
their source. For those three the script runs cloc over the whole checkout
and keeps the by-language totals. It never asks for a per-file report, opens
no file, and refuses to build them. Their one figure, "whole repository",
includes tests, web front ends, mobile apps and tools. The same figure is
given for every other source so there is something to hold it against.
*Since:* on 27 December 2026 Tranquil was built and run, as a closed box, for
[the comparison under load](../side-by-side). Its source was still not read.

### Repo engine alone

The closest thing to a like-for-like row: the code that parses identifiers,
encodes records, builds the tree, signs commits and reads and writes CAR
files. The table says what each side's figure holds, because the split is not
the same. Ours writes CBOR, CIDs, base32, base58 and varints itself and takes
curve arithmetic and SHA-2 from third-party crates. Most others take CBOR,
CIDs and multibase from third-party libraries too, so their figure covers
less; atproto-crates, vlpds, zat and millipds's `cbrrr` write their own.
Cocoon, Cirrus, pds.js, Alteran, micropod and picopds have no row: their repo
code is third-party (indigo, `@atproto/repo`, `@atcute`) or not separable by
directory.

### Third-party dependencies

What a shipped build pulls in that the project's authors did not write. The
unit depends on the build tool:

- **Rust**: `cargo tree --locked -e normal --prefix none -p <package> --target
  aarch64-unknown-linux-musl`, distinct crate names, minus workspace members
  and the same author's sibling crates. Normal edges only: build scripts'
  dependencies and test dependencies are not counted; proc-macro crates are,
  although they only run at build time. Where a
  repo pins a toolchain that is not installed (rsky 1.86, vlpds 1.100.0) the
  command ran under Rust 1.97.0. `Cargo.lock, every entry` is a second,
  cruder count: all `[[package]]` entries, which covers every program in the
  workspace, all platforms, and build and test dependencies.
- **Go**: `go list -deps` on the main package, distinct modules, minus the
  standard library and the module itself. Cocoon asks for Go 1.26.10; this
  ran with Ubuntu's Go 1.26.8 against a copy of `go.mod` with the `go` line
  lowered, the checkout untouched. `go.mod` gives 134 required modules, an
  upper bound.
- **Node with a pnpm lockfile**: a walk of `pnpm-lock.yaml` from the server's
  package through `dependencies` and `optionalDependencies` (not dev),
  counting distinct `name@version` that would install on x86-64 Linux with
  glibc. Workspace packages are followed and not counted. For the reference
  there are two rows: the monorepo package, and the distribution wrapper,
  where the `@atproto` packages come from the registry and are counted as
  first-party.
- **Alteran**: the same walk over `deno.lock`, starting from the
  `dependencies` in `package.json`. Astro is listed there as a runtime
  dependency and brings its build chain: without `astro`, `astro-icon` and
  the icon set the same walk reaches 93 packages on all platforms, against
  471 with them.
- **micropod** has no lockfile. `13` is its direct dependencies; `155` is
  what `npm install --package-lock-only --omit=dev` resolves today.
- **Python**: no project has a lockfile. The count is what `pip install
  --dry-run --ignore-installed --report` would install for the declared
  dependencies, resolved on the day, on CPython 3.13.
- **Zig, OCaml**: direct dependencies from the manifest only. zds's five are
  an HTTP server, a WebSocket library, a SQLite binding, a metrics library and
  a WebAuthn library, all hosted under one tangled.org account. Their own
  dependencies are not followed; the attempt to build zds showed at least
  three more (an older WebSocket library, a deflate library and zlib).
  pegasus's `dune.lock` holds 273 packages, build tools included.
- **Tranquil, ezpds**: the number of `[[package]]` entries in `Cargo.lock`,
  and nothing else. Compare it with the `Cargo.lock, every entry` rows, not
  with the `cargo tree` rows. **MetalBear** has no lockfile in its top
  directory and is not counted.

### Shipped size

Built for the host, x86-64 Linux with glibc, with each project's own release
settings, 25 minutes allowed per build. A binary is reported as built and
again after GNU `strip` with no options. "dynamic" means the file names a
dynamic loader.

- **Rust**: `cargo build --release --locked` for the server's package, with
  the features the project's Dockerfile passes where there is one. Release
  profiles differ: ours is `opt-level = "s"`, LTO, one codegen unit,
  `panic = "abort"`, stripped; rsky, atproto-crates and rustproto use cargo's
  defaults; vlpds uses opt-level 3 with thin LTO and, from its
  `.cargo/config.toml`, `target-cpu=native`.
- **Go**: Cocoon's Makefile command, with Go 1.26.8 as above.
- **Node**: the size of `node_modules` after the production install the
  project's Dockerfile runs, each file counted once. micropod has no
  Dockerfile and no lockfile, so for it the install is `npm install
  --omit=dev --ignore-scripts` on a copy of its `package.json`. The Node
  runtime is separate: the `node` binary here is 123,557,432 bytes.
- **Python**: the declared dependencies installed with `pip install --target`
  into an empty directory. The runtime is separate: 31,150,928 bytes for the
  `python3.13` binary and 12,479,051 for its standard library without tests.
- **Ours** was not built by the script. The x86-64 figure is the size of
  `target/release/solarpds` as the last build left it, with the server
  linked in. The ARM and RISC-V figures were measured separately the same
  day, before the HTTP layer existed, and are entered in `sources.toml` by
  hand.
- **Their docs**: figures a project publishes, quoted with the file they came
  from. Not checked.

### What each one does

Not measured. Taken from [the earlier report](../../pds-anatomy-and-implementations.md),
so that nobody reads the tables as like for like.

## The tables

### Lines of code

Code lines as cloc counts them: no blank lines, no comments, no data or documentation languages. A second figure in brackets is the same count with inline tests cut out (Rust and Zig only). The last column is every tracked file of the main repository, whatever it is for, and is the only figure the mechanically counted sources have.

| | server | first-party libraries | web UI | tests | generated | whole repository |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Solar PDS (ours, unfinished) | 2,666 (2,584) | 3,381 (3,160) |  | 7,075 |  | 17,084 (Rust 14,706, Python 1,135, HTML 1,018) |
| reference PDS | 27,291 | 44,110 | 16,101 | 80,042 | 314 | 372,460 (TypeScript 367,792, Protocol Buffers 1,714, Handlebars 918) |
| rsky-pds | 61,401 (45,655) | 30,697 (16,302) |  | 20,348 | 18,370 | 182,257 (Rust 177,692, HTML 1,913, SQL 1,362) |
| atproto-crates PDS | 121,243 (81,791) | 68,626 (38,853) |  | 101,286 |  | 408,285 (Rust 397,630, JavaScript 6,582, HTML 2,014) |
| vlpds | 94,234 (77,829) | 14,647 (10,724) | 33,361 | 82,445 |  | 215,257 (Rust 157,501, TypeScript 25,924, Python 12,075) |
| rustproto | 32,646 (27,973) |  |  | 1,922 |  | 38,824 (Rust 38,824) |
| Cocoon | 23,993 |  |  | 26,257 |  | 50,250 (Go 48,466, CSS 888, HTML 692) |
| zds | 39,005 (32,495) | 17,992 (10,695) |  | 8,626 | 17 | 57,945 (Zig 37,357, C/C++ Header 10,680, JavaScript 3,864) |
| pegasus | 14,101 | 8,348 |  | 6,154 | 7,952 | 36,866 (OCaml 36,485, SQL 220, JavaScript 97) |
| Cirrus | 8,884 | 8,326 |  | 19,089 |  | 66,740 (TypeScript 65,331, HTML 910, JavaScript 467) |
| pds.js | 15,933 | 4,799 | 10,158 | 32,132 | 3,806 | 140,478 (JavaScript 118,632, JSX 20,260, CSS 1,150) |
| Alteran | 15,718 |  |  | 9,989 |  | 27,848 (TypeScript 27,247, JavaScript 339, SQL 262) |
| micropod | 4,727 |  |  | 3,195 |  | 8,118 (JavaScript 8,118) |
| arroba | 3,525 | 786 |  | 8,180 |  | 9,555 (Python 9,514, CSS 23, HTML 18) |
| millipds (archived) | 2,736 | 2,286 |  | 2,258 |  | 4,697 (Python 4,548, HTML 149) |
| picopds (archived) | 1,104 |  |  | 19 |  | 1,123 (Python 1,123) |
| Tranquil | not separable | not separable | not separable | not separable | not separable | 235,934, counted without opening files (Rust 204,965, TypeScript 12,321, Svelte 11,739) |
| MetalBear | not separable | not separable | not separable | not separable | not separable | 71,052, counted without opening files (C 54,930, C++ 5,722, Svelte 5,064) |
| ezpds | not separable | not separable | not separable | not separable | not separable | 246,355, counted without opening files (Rust 188,193, Svelte 24,939, TypeScript 22,088) |

### Repo engine alone

| | code lines (inline tests cut) | what is in the figure |
| --- | ---: | --- |
| Solar PDS (ours, unfinished) | 3,381 (3,160) | syntax, DRISL (CBOR, CID, base32, base58 and varints written here), the tree, commits, CAR and key handling. Curve arithmetic and SHA-2 come from third-party crates |
| reference PDS | 7,442 | packages repo, car, syntax, crypto, common-web, lex-cbor, lex-data and lex-json: everything packages/repo depends on inside the workspace. CBOR (cborg), CIDs and multibase (multiformats), curves and hashes (@noble) are third-party |
| rsky-pds | 10,311 (6,499) | rsky-repo, rsky-syntax, rsky-crypto and rsky-common. CBOR (serde_ipld_dagcbor), CIDs, multibase and the curves (secp256k1, p256) are third-party |
| atproto-crates PDS | 21,144 (11,978) | atproto-repo (tree, commits), atproto-dasl (CBOR, CIDs, CAR, written here) and atproto-record (AT-URIs, TIDs, datetimes, and also community lexicon types). Keys live in atproto-identity, which is left out because it is mostly DID and handle resolution; curves and hashes are third-party |
| vlpds | 7,733 (5,977) | the whole of vlatproto: DAG-CBOR, CIDs, TIDs, CAR and the tree written there, and also firehose frames, PLC operations, DID resolution and HTTP clients, which cannot be split off by directory. vlpds's own lazy tree (src/mst_lazy.rs, src/mst_store.rs) is added. Curves are third-party |
| rustproto | 2,965 (2,074) | src/mst, src/repo and src/uri. What they delegate was not checked beyond the manifest: curves (k256, p256) and SHA-2 are third-party crates, and no CBOR or CID crate is listed |
| zds | 8,453 (4,773) | zat's src/internal/repo (CBOR, CAR and the tree, written there), src/internal/syntax and src/internal/crypto. Whether zat's crypto wraps Zig's standard library was not checked |
| pegasus | 3,294 | mist (repo and tree), ipld (DAG-CBOR, CIDs, CAR per its description) and kleidos (k256 and p256 signing on top of third-party curve code) |
| arroba | 1,311 | arroba/mst.py, repo.py, diff.py, storage.py and util.py. DAG-CBOR (dag-cbor, libipld), CIDs (multiformats), CAR (carbox) and curves (cryptography) are third-party |
| millipds (archived) | 2,286 | atmst (tree, block stores, CAR) and cbrrr (DAG-CBOR and CIDs in C), both at their latest commit, not at a version millipds pins. Commits and signing are inside millipds and not separable by directory; curves come from cryptography |

### Third-party dependencies

| | count | what is counted | first-party, not counted |
| --- | ---: | --- | ---: |
| solar-pds: cli (solarpds): core, store, SQLite, http and server | 37 | distinct crate names in the normal-dependency tree, not counting first-party crates | 8 |
| solar-pds: core and store (solarpds-store) | 36 | distinct crate names in the normal-dependency tree, not counting first-party crates | 5 |
| solar-pds: core alone (solarpds-repo) | 27 | distinct crate names in the normal-dependency tree, not counting first-party crates | 4 |
| solar-pds: Cargo.lock, every entry | 67 | every entry in Cargo.lock: all platforms, build, test and optional dependencies and the project's own packages included |  |
| reference: packages/pds in the monorepo | 294 | distinct name@version in the production closure (dependencies and optional dependencies, not dev) that install on x86-64 Linux with glibc, outside the workspace | 43 |
| reference: distribution wrapper (service/), as installed | 268 | distinct name@version in the production closure (dependencies and optional dependencies, not dev) that install on x86-64 Linux with glibc, outside the workspace and not first-party | 67 |
| rsky: rsky-pds | 467 | distinct crate names in the normal-dependency tree, not counting first-party crates | 10 |
| rsky: Cargo.lock, every entry | 1079 | every entry in Cargo.lock: all platforms, build, test and optional dependencies and the project's own packages included |  |
| atproto-crates: atproto-pds, features the Dockerfile builds (clap, smtp, metrics, hickory-dns) | 287 | distinct crate names in the normal-dependency tree, not counting first-party crates | 11 |
| atproto-crates: atproto-pds, default features | 267 | distinct crate names in the normal-dependency tree, not counting first-party crates | 11 |
| atproto-crates: Cargo.lock, every entry | 529 | every entry in Cargo.lock: all platforms, build, test and optional dependencies and the project's own packages included |  |
| vlpds: vlpds, default features | 361 | distinct crate names in the normal-dependency tree, not counting first-party crates | 7 |
| vlpds: Cargo.lock, every entry | 558 | every entry in Cargo.lock: all platforms, build, test and optional dependencies and the project's own packages included |  |
| rustproto: rustproto | 203 | distinct crate names in the normal-dependency tree, not counting first-party crates | 1 |
| rustproto: Cargo.lock, every entry | 286 | every entry in Cargo.lock: all platforms, build, test and optional dependencies and the project's own packages included |  |
| cocoon: cmd/cocoon | 124 | distinct modules that supply at least one package to the build of ./cmd/cocoon, not counting the standard library or the module itself | 1 |
| cocoon: go.mod | 134 | modules required in go.mod, direct and indirect: an upper bound, since not all of them end up in the binary |  |
| zds: zds | 5 | direct dependencies only, from build.zig.zon, not counting lazy ones or first-party ones; their own dependencies are not followed | 1 |
| zds: zat | 2 | direct dependencies only, from build.zig.zon, not counting lazy ones or first-party ones; their own dependencies are not followed | 0 |
| pegasus: pegasus and its libraries | 45 | direct dependencies only, from dune-project, of the packages frontend hermes hermes-cli hermes_ppx ipld kleidos mist pegasus, not counting each other, ocaml or dune | 8 |
| cirrus: packages/pds | 148 | distinct name@version in the production closure (dependencies and optional dependencies, not dev) that install on x86-64 Linux with glibc, outside the workspace | 2 |
| pdsjs: container image (docker/) | 45 | distinct name@version in the production closure (dependencies and optional dependencies, not dev) that install on x86-64 Linux with glibc, outside the workspace | 11 |
| alteran: package.json dependencies | 402 | distinct name@version reachable in deno.lock from the dependencies (not devDependencies) in package.json, that install on x86-64 Linux |  |
| micropod: package.json, resolved today | 155 | distinct name@version npm resolves today for the dependencies in package.json (not dev), that install on x86-64 Linux; the repository has no lockfile |  |
| micropod: package.json, direct | 13 | direct dependencies only, from package.json: the repository has no lockfile |  |
| arroba: pyproject.toml dependencies, no extras | 41 | distributions pip would install for the declared dependencies on this machine (resolved today; the project has no lockfile) |  |
| millipds: pyproject.toml dependencies, no extras | 25 | distributions pip would install for the declared dependencies on this machine (resolved today; the project has no lockfile) |  |
| picopds: requirements.txt | 22 | distributions pip would install for the declared dependencies on this machine (resolved today; the project has no lockfile) |  |
| tranquil: Cargo.lock | 911 | every entry in Cargo.lock: all platforms, build, test and optional dependencies and the project's own packages included |  |
| ezpds: Cargo.lock | 907 | every entry in Cargo.lock: all platforms, build, test and optional dependencies and the project's own packages included |  |

### Shipped size

| | origin | size | stripped | files | linkage | note |
| --- | --- | ---: | ---: | ---: | --- | --- |
| solar-pds: solarpds, x86-64 Linux, glibc, as found in target/release: solarpds | measured here, not built by this script | 1,732,216 |  | 1 | dynamic | release profile: opt-level s, LTO, one codegen unit, panic=abort, stripped by cargo. The size of a file an earlier build left in target/; this script did not build it |
| solar-pds: solarpds with SQLite and the read-only server, aarch64 Linux, static musl | built by tools/build-static.sh on 1 Dec 2026, entered by hand | 1,829,888 |  |  | static | same release profile, stripped |
| solar-pds: solarpds with SQLite and the read-only server, armv7 Linux, static musl | built by tools/build-static.sh on 1 Dec 2026, entered by hand | 1,796,448 |  |  | static | same release profile, stripped |
| solar-pds: solarpds with SQLite and the read-only server, x86-64 Linux, static musl | built by tools/build-static.sh on 1 Dec 2026, entered by hand | 1,984,808 |  |  | static | same release profile, stripped |
| solar-pds: protocol core alone, riscv32imc, no operating system | measured by tools/budget.py on 1 Dec 2026, entered by hand | 144,746 |  |  | static | bytes of flash (code and read-only data) of probes/footprint, which links every part of the core and none of the store or server. With the HTTP layer linked in as well it is 160,686 |
| reference: production install of the distribution wrapper: node_modules/ | built here | 139,669,535 |  | 20866 |  | the command the Dockerfile runs. The published @atproto packages hold built JavaScript. The Node runtime is not included. 400 packages installed |
| reference: production install of the distribution wrapper: ./ | built here | 139,803,696 |  | 20870 |  | the command the Dockerfile runs. The published @atproto packages hold built JavaScript. The Node runtime is not included |
| reference: for scale: the Node runtime on this machine (node 22 binary) | measured here, not built by this script | 123,557,432 |  | 1 | dynamic | every Node implementation needs one of these beside its install; the reference's image uses Node 24 |
| reference: memory recommended for 1 to 20 users | their docs |  |  |  |  | 1 GB of RAM |
| rsky: rsky-pds, release, x86-64 Linux glibc: rsky-pds | built here | 121,931,840 | 93,744,880 | 1 | dynamic | release profile is cargo's default with debug off. The repo pins Rust 1.86; built with 1.97.0 |
| atproto-crates: pds, release, features of Dockerfile.pds, x86-64 Linux glibc: pds | built here | 57,572,240 | 44,372,664 | 1 | dynamic | release profile is cargo's default (no LTO, not stripped) |
| vlpds: vlpds, release, x86-64 Linux glibc: vlpds | built here | 82,360,960 | 63,579,448 | 1 | dynamic | release profile: opt-level 3, thin LTO; debug info off as in its Dockerfile. Its .cargo/config.toml sets target-cpu=native. The repo pins Rust 1.100.0; built with 1.97.0. The web UI is not built first |
| vlpds: memory | their docs, as quoted in the earlier report |  |  |  |  | over 768 MiB fixed. Not found again in this pass |
| rustproto: rustproto, release, x86-64 Linux glibc: rustproto | built here | 16,780,336 | 12,745,616 | 1 | dynamic | release profile is cargo's default (no LTO, not stripped). Links the system OpenSSL through native-tls |
| cocoon: cocoon, x86-64 Linux glibc, cgo on: cocoon | built here | 53,288,992 | 38,141,176 | 1 | dynamic | the Makefile's build command. go.mod asks for Go 1.26.10; built with Ubuntu's 1.26.8 from a copy of go.mod with the go line lowered, the checkout unchanged |
| cocoon: cocoon, amd64, stripped | earlier report, measured by hand on 28 Nov 2026 |  | 38,100,000 |  |  | 38.1 MB as written there; 35.6 MB for arm64 |
| zds: zds, ReleaseSafe, x86-64 Linux glibc | tried here, not built |  |  |  |  | failed with exit code 1. From the log: ./build.zig.zon:33:20: error: HTTP response read failure: ConnectionResetByPeer Zig 0.17.1 is the version zds asks for, but its package fetcher could not download the dependencies through this machine's HTTPS proxy. Fetching the tangled.org archives with curl worked; two further dependencies (zzstoatzz/pmdeflate v0.1.1 and madler/zlib v1.3.2) are GitHub archive URLs, which the proxy refuses with 403, so the build was not taken further. |
| zds: zds binary in its container image | their docs | 13,600,000 |  |  |  | 13.6 MB with zlib-compressed debug info, down from 29.9 MB; architecture not stated |
| zds: memory on a Raspberry Pi 1 | an operator's README, as quoted in the earlier report |  |  |  |  | about 7 MB, no method given |
| pegasus: pegasus binary | not built here |  |  |  |  | needs OCaml 5.4.1 and dune 3.23 or later; Ubuntu 24.04 offers OCaml 4.14.1 and dune 3.14 |
| cirrus: worker bundle | not measured |  |  |  |  | runs only on Cloudflare Workers; there is no binary or install to weigh, and no one-command bundle step was found in the manifests |
| pdsjs: production install for the container image: node_modules/ | built here | 96,212,501 |  | 9024 |  | the install command of its Dockerfile. pnpm's filter also follows the dev link from packages/node to account-ui, so that package's dependencies (React and others) are installed too; the lockfile walk in deps.tsv does not count them. The source is plain JavaScript and runs unbuilt. The Node runtime is not included. 68 packages installed |
| pdsjs: production install for the container image: packages/core/src/ | built here | 732,934 |  | 43 |  | the install command of its Dockerfile. pnpm's filter also follows the dev link from packages/node to account-ui, so that package's dependencies (React and others) are installed too; the lockfile walk in deps.tsv does not count them. The source is plain JavaScript and runs unbuilt. The Node runtime is not included |
| pdsjs: production install for the container image: packages/node/src/ | built here | 24,287 |  | 1 |  | the install command of its Dockerfile. pnpm's filter also follows the dev link from packages/node to account-ui, so that package's dependencies (React and others) are installed too; the lockfile walk in deps.tsv does not count them. The source is plain JavaScript and runs unbuilt. The Node runtime is not included |
| pdsjs: production install for the container image: packages/storage-sqlite/src/ | built here | 48,526 |  | 3 |  | the install command of its Dockerfile. pnpm's filter also follows the dev link from packages/node to account-ui, so that package's dependencies (React and others) are installed too; the lockfile walk in deps.tsv does not count them. The source is plain JavaScript and runs unbuilt. The Node runtime is not included |
| pdsjs: production install for the container image: packages/blobs-fs/src/ | built here | 6,087 |  | 1 |  | the install command of its Dockerfile. pnpm's filter also follows the dev link from packages/node to account-ui, so that package's dependencies (React and others) are installed too; the lockfile walk in deps.tsv does not count them. The source is plain JavaScript and runs unbuilt. The Node runtime is not included |
| pdsjs: production install for the container image: packages/lexicon-resolver/src/ | built here | 140,644 |  | 8 |  | the install command of its Dockerfile. pnpm's filter also follows the dev link from packages/node to account-ui, so that package's dependencies (React and others) are installed too; the lockfile walk in deps.tsv does not count them. The source is plain JavaScript and runs unbuilt. The Node runtime is not included |
| pdsjs: production install for the container image: packages/spaces/src/ | built here | 235,543 |  | 31 |  | the install command of its Dockerfile. pnpm's filter also follows the dev link from packages/node to account-ui, so that package's dependencies (React and others) are installed too; the lockfile walk in deps.tsv does not count them. The source is plain JavaScript and runs unbuilt. The Node runtime is not included |
| alteran: worker bundle | not measured |  |  |  |  | runs only on Cloudflare Workers |
| micropod: production install: node_modules/ | built here | 56,583,943 |  | 6464 |  | the repository has no lockfile, so versions are whatever npm resolves today. Install scripts off. Its own source is 18 files beside this. The Node runtime is not included. 158 packages installed |
| arroba: declared dependencies installed with pip: site/ | built here | 61,569,506 |  | 1720 |  | into an empty directory. Includes lexrpc. arroba's own source and the Python runtime are not included. 41 distributions, of which pip built 1 from source: grapheme |
| millipds: declared dependencies installed with pip: site/ | built here | 38,670,246 |  | 653 |  | into an empty directory. Includes atmst and cbrrr. millipds's own source and the Python runtime are not included. 25 distributions, of which pip built 2 from source: cbrrr docopt |
| picopds: declared dependencies installed with pip: site/ | built here | 28,870,149 |  | 544 |  | into an empty directory. picopds's own source and the Python runtime are not included. 22 distributions |
| picopds: for scale: the Python runtime on this machine (python3.13 binary) | measured here, not built by this script | 31,150,928 |  | 1 | dynamic | every Python implementation needs this and the standard library beside its install |
| picopds: for scale: the Python standard library on this machine | measured here, not built by this script | 12,479,051 |  | 566 |  | without installed packages, bytecode caches and the test suites |
| tranquil: binary | not built |  |  |  |  | never built here (licence rule). No binary size or memory figure was found in its README or docs |
| metalbear: binary | their docs | 79,000 |  |  | dynamic | 79 KB; container image 176 MB, same table. Measured by its author on an Apple laptop in Docker. The earlier report says, from its docs, that it links system libraries |
| metalbear: memory | their docs |  |  |  |  | 12.7 MiB idle; 29.5 MiB peak under load |
| ezpds: binary | not built |  |  |  |  | never built here (licence rule). No binary size was found in its README or top-level docs |
| ezpds: memory in production | their docs, as quoted in the earlier report |  |  |  |  | about 470 MB average. Not found again in this pass |

### What each one does

| | commit | date | accounts | what it can do |
| --- | --- | --- | --- | --- |
| Solar PDS (ours, unfinished) | `870ca7f1c1` plus uncommitted changes | 2026-12-01 | one | Repo engine (tree, commits, signatures, CAR), a SQLite store, CAR import and export, a command line, and a server for the calls that need no signing in. No writes over HTTP, auth, OAuth, blobs or firehose yet |
| reference PDS | `fd0f815af7` | 2026-11-30 | many | Full PDS: Sync 1.1 firehose, app passwords, OAuth server, email 2FA, migration, lexicon validation, read-after-write, Spaces key rollout |
| rsky-pds | `803c8a722f` | 2026-11-27 | many | Full PDS: Sync 1.1, app passwords, OAuth, migration, read-after-write, Spaces. Record validation is type and blob limits only |
| atproto-crates PDS | `4a8b9a4a94` | 2026-11-27 | many | Full PDS: Sync 1.1, app passwords, OAuth, passkeys, migration with a wizard, full record validation, Spaces. No read-after-write |
| vlpds | `1b7958e32e` | 2026-11-27 | many, clustered | Full PDS on an object-store bucket, clustered: Sync 1.1, scoped app passwords, OAuth, TOTP, email codes and passkeys, migration, read-after-write, Spaces behind a flag (features from its docs) |
| rustproto | `ff0712ba0b` | 2026-11-30 | one | PDS with Sync 1.1, OAuth, passkeys and Spaces; migration is activate and deactivate only. One crate that also holds command-line tools |
| Cocoon | `ec9eb18098` | 2026-11-21 | many | Full PDS: Sync 1.1, OAuth, email codes, TOTP and YubiKey, migration, Spaces. No app passwords, no record validation, no read-after-write |
| zds | `b5a217f5a7` | 2026-11-30 | many | Full PDS: Sync 1.1, app passwords, OAuth, passkeys, migration, Spaces behind a flag; validation for about 20 record types. No read-after-write |
| pegasus | `1cb3fc2193` | 2026-11-29 | many | PDS with OAuth, passkeys and TOTP, migration. No app passwords, no Spaces. Sync 1.1 behaviour not read |
| Cirrus | `0b6c907948` | 2026-11-28 | one | Single-account PDS on Cloudflare Workers: Sync 1.1, app passwords, OAuth, passkeys, migration, 19 bundled schemas, Spaces behind a flag |
| pds.js | `72a7c998bd` | 2026-10-24 | one | Single-account PDS: Sync 1.1, app passwords, OAuth, passkeys, migration, record validation, Spaces as an optional package |
| Alteran | `1da7f6c07f` | 2026-11-10 | one | Single-account PDS on Cloudflare Workers: app passwords, OAuth. Sync 1.1 only partly; migration described but not in code |
| micropod | `3b70ae145d` | 2026-11-10 | one | Single-account PDS with OAuth. No Sync 1.1 fields, no app passwords, no migration, no record validation |
| arroba | `fe5836c27e` | 2026-11-29 | many | A library an app embeds, not a server on its own: repo, tree, Sync 1.1 firehose, XRPC handlers, import. No OAuth server, no app passwords |
| millipds (archived) | `faf0c36ba6` | 2025-10-09 | a few, created by CLI | Small PDS: Sync 1.1 firehose except #sync, an OAuth stub. No app passwords, no migration, no record validation |
| picopds (archived) | `4fe7292cc3` | 2024-11-15 | one, hard-coded | One hard-coded account: repo, basic XRPC and a firehose without Sync 1.1 fields |
| Tranquil | `8846bec3ec` | 2026-11-30 | many | From its docs, as in the earlier report: full PDS with scoped app passwords, OAuth, passkeys and TOTP, migration with a web migrator; Postgres by default |
| MetalBear | `3dd15fa8c2` | 2026-11-25 | many, with a single-user switch | From its docs, as in the earlier report: PDS with app passwords, OAuth, TOTP and a passkey module, migration out and partly in; no Spaces |
| ezpds | `3ad2bd47c1` | 2026-11-27 | many, invite-only | From its docs, as in the earlier report: full PDS with app passwords, OAuth, device-key sessions, migration, read-after-write, Spaces |

## Where this differs from the earlier report

The earlier pass (28 November, by hand) is in the "Basics" table of
[the report](../../pds-anatomy-and-implementations.md). Its line counts are
higher than these almost everywhere, and for one reason: it counted every
line, and this pass counts code lines only. Taking cloc's blank and comment
lines back in reproduces most of the earlier figures:

| | earlier | this pass, code lines | this pass, all lines, same scope |
| --- | ---: | ---: | ---: |
| reference PDS, server | 27k | 27,291 | 32,344 |
| rsky-pds | 94k, of which 21k generated | 61,401, plus 18,370 generated | 90,488, of which 20,891 generated |
| atproto-crates PDS | 174k | 121,243 | 177,864 |
| vlpds | 115k | 94,234 | 114,252 |
| rustproto | 45k | 32,646, or 36,902 with `src/cli` | 43,102, or 48,464 with `src/cli` |
| Cocoon | 28k | 23,993 | 29,236 |
| zds | 30k | 39,005 | 44,545 |
| zat | 28k | 17,992 | 23,106, test files left out |
| pegasus | 27k | 22,449 (server and libraries) | 26,030 |
| Cirrus, server | 11k | 8,884 | 11,935 |
| Cirrus, OAuth and Spaces | 4.9k and 6.3k | 8,326 | 11,104 |
| pds.js | 21k core | 15,933 for six packages; 13,435 for `packages/core/src` | 24,730; 21,188 for `packages/core/src` |
| Alteran | 19k | 15,718 | 19,086 |
| micropod | 5.5k | 4,727 | 5,501 |
| arroba | 7k | 3,525 | 7,022 |
| millipds | 3.6k | 2,736 | 3,757 |
| picopds | 1.6k | 1,104 | 1,525 |

What is left after that:

- **zds**: 30k earlier, 39,005 code lines now. Not fully explained. The
  earlier commit was 0.18.4 from 24 November and this one is 0.25.0 from 30
  November; cloc gives 32,161 lines of Zig code in `src/` for the old commit
  and 34,870 for the new one, test files left out in both. This pass also
  counts 4,135 lines of JavaScript, HTML, CSS and C in `src/`, and leaves out
  10,680 lines of vendored `stb` headers. How the earlier 30k was arrived at
  is not recorded.
- **zat**: 28k earlier, 17,992 now. The earlier figure took in test files and
  every line.
- **Cirrus**: the earlier 11k for the server left out `src/cli`, as this pass
  does; with blank lines and comments this pass gives 11,935.
- **rsky dependencies**: the earlier report says "about 680 packages in its
  lockfile closure". This pass gets 467 crate names in the shipped build, 553
  with build and test dependencies for all targets, and 1,079 entries in
  `Cargo.lock`. 680 was not reproduced.
- **reference dependencies**: "402 locked packages" earlier was the wrapper's
  lockfile at 0.5.69. That lockfile now has 413 entries at 0.6.0; 335 of them
  (268 third-party, 67 `@atproto`) are in the production closure for x86-64
  Linux, and the install put 400 package directories on disk.
- **ezpds**: "about 148k" earlier came from its docs. The whole repository is
  246,355 code lines here, 188,193 of them Rust. Its top-level directories
  include `ios`, `sites`, `apps`, `tools` and `vendor`, so the figure covers
  far more than the server, and the two do not measure the same thing.
- **Cocoon binary**: 38.1 MB stripped earlier, 38,141,176 bytes now, same
  commit.

## What could not be measured

- **zds binary.** Zig 0.17.1 is here (the `ziglang` pip package) and is the
  version zds asks for, but `zig build` could not fetch its dependencies
  through this machine's HTTPS proxy ("HTTP response read failure:
  ConnectionResetByPeer"). Fetching the same tangled.org archives with curl
  worked. Two further dependencies are GitHub archive URLs
  (`zzstoatzz/pmdeflate` v0.1.1 and `madler/zlib` v1.3.2), which the proxy
  refuses with 403, and the attempt stopped there. The size in the table is
  the one its changelog publishes.
- **pegasus binary.** Needs OCaml 5.4.1 and dune 3.23 or later. Ubuntu 24.04
  offers OCaml 4.14.1 and dune 3.14, and no compiler was downloaded.
- **Cirrus and Alteran size.** They run only on Cloudflare Workers. There is
  no binary and no install to weigh, and neither manifest has a script that
  produces the Worker bundle. Cirrus has a library build (`tsdown`), which
  was not run.
- **Tranquil, MetalBear, ezpds: everything but two numbers.** AGPL, so never
  opened and never built. Their lines cannot be split into server, libraries,
  tests and generated code, there is no inline-test figure, and the only
  dependency count is the lockfile total. MetalBear has no lockfile in its
  top directory, so it has no dependency count at all; the earlier report
  says, from its docs, that it links system libraries.
- **Dependencies of dependencies for zds and pegasus.** Only the direct ones
  in the manifest are counted. Zig could not resolve the rest here, and
  pegasus's `dune.lock` holds 273 packages, build tools and test libraries
  among them, and was not walked.
- **Two published figures.** The earlier report quotes "about 470 MB average"
  for ezpds and "over 768 MiB fixed" for vlpds from their docs. A search of
  each README and top-level docs for those figures did not find them again,
  so they are repeated here on the earlier report's word.
- **Memory, idle behaviour and power.** Not part of this pass. The earlier
  report's footprint table has what is known.
- **Variance.** Each build ran once. The counts come out the same on every
  run for a given commit, except the resolutions without a lockfile
  (micropod and the Python projects), which change as packages are released.

## Caveats

- **Ours is unfinished.** Auth, OAuth, blobs, writes and a firehose will add
  code and dependencies. The server column for ours is a store, a command
  line and read-only endpoints, and will grow.
- **Line counts reward terseness and delegation.** A project that hands CBOR,
  CIDs or the whole repo layer to a dependency shows fewer lines, and the
  dependency count is where that shows up instead. Neither column says
  anything about correctness.
- **The split between server and library is by directory.** rustproto and
  Cocoon keep everything in one place and show no libraries; the reference
  spreads the same work over 44 packages.
- **Tests are found by path, plus two heuristics for inline tests.** Projects
  that keep tests somewhere unusual will have them counted as code.
- **Generated code is only caught by name or marker.** Generated files with
  neither are counted as code.
- **Dependency counts use different units** for different build tools, and
  four of the projects have no lockfile (micropod, arroba, millipds,
  picopds), so their counts are what resolved on the day.
- **Release profiles differ.** Ours is built for size; the others are built
  for speed or with cargo's defaults, mostly without LTO. Their binaries would
  be smaller with our profile, and the comparison does not show by how much.
- **x86-64 versus ARM.** Every size built here is for x86-64 with glibc,
  dynamically linked. Ours on ARM is a static musl binary. Our x86-64 figure
  is the nearest like-for-like and it is dynamically linked too.
- **A binary is not the whole install.** The dynamically linked binaries
  need the system's C library, and rustproto the system's OpenSSL; Node and
  Python projects need the runtime; MetalBear's 79 KB binary ships in a 176 MB
  image, by its own README, and links system libraries, by the earlier
  report's reading of its docs.
- **Toolchains were not always the ones pinned.** rsky pins Rust 1.86 and
  vlpds 1.100.0; both were handled with 1.97.0. Cocoon asks for Go 1.26.10 and
  was built with 1.26.8. The reference's image uses Node 24; the runtime
  weighed here is Node 22.
- **One run each**, on a shared machine. Sizes and counts do not depend on the
  load. Build times in `sizes.tsv` do, and are not a result.
- **The three AGPL projects were counted blind.** Their figures cannot be
  split into server, tests and front end, and nobody checked what the
  languages cloc reports are used for.

### Summary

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

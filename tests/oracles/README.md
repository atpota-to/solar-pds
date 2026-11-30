# oracles

Other implementations, run next to ours on the same input so the answers can
be compared. They are used only for testing and never linked into anything we
ship.

| folder | what it runs | licence |
| --- | --- | --- |
| `reference-ts` | The tree from Bluesky's reference implementation, `@atproto/repo` from npm, pinned in `package.json` | MIT or Apache-2.0 |

`tools/compare-reference.sh` generates a script of random tree operations with
ours, runs it through the oracle, and compares the root hash at every
checkpoint. It needs Node and a network connection the first time, to fetch
the package, so it is not part of `cargo test`.

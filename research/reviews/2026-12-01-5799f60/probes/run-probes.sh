#!/bin/sh
# Runs the review12 probes against the worktree given, printing what each
# found. First copy the four *-probe_*.rs files here into the worktree as
# crates/<crate dir>/tests/review12_probe_<name>.rs.
# Needs npm ci in tests/oracles/reference-pds there.
W="$1"
P="$(cd "$(dirname "$0")" && pwd)"
S="$(mktemp -d)"
echo
echo "== probes/compare-lexicons.mjs: the reference's compiled record schemas against lexicons.txt"
echo "   (the app.bsky.ageassurance.defs#access lines are this probe's own artefact: plain strings"
echo "   with knownValues are one memoized l.string() object in the reference, so the probe names"
echo "   them after the first definition it finds; they are the same constraint on both sides)"
node "$P/compare-lexicons.mjs" "$W"
echo
echo "== probes/validation-corpus.mjs, validation-reference.mjs, review12_probe_validate.rs, validation-compare.py"
node "$P/validation-corpus.mjs" "$W" > "$S/corpus.jsonl"
node "$P/validation-reference.mjs" "$W" "$S/corpus.jsonl" > "$S/reference.txt"
(cd "$W" && CORPUS="$S/corpus.jsonl" OUT="$S/solar.txt" cargo test -q -p solarpds-server --test review12_probe_validate > /dev/null 2>&1)
python3 -I "$P/validation-compare.py" "$S/corpus.jsonl" "$S/reference.txt" "$S/solar.txt"
echo
echo "== probes/formats-fuzz.mjs and review12_probe_formats.rs: string formats, 4000 mutations a format"
node "$P/formats-fuzz.mjs" "$W" 4000 > "$S/formats.jsonl"
(cd "$W" && FORMATS="$S/formats.jsonl" cargo test -q -p solarpds-lexicon --test review12_probe_formats -- --nocapture 2>&1) \
  | grep ' differ\|reference Some' | sed 's/^/  /' | sort | awk '{print} END {}' | head -100
echo
echo "== probes/reference-records.py: the reference PDS run on this machine, and solarpds serve (debug)"
python3 -I "$P/reference-records.py" "$W" "$W/target/debug/solarpds"
echo
echo "== review12_probe_migration.rs (release): the upgrade to schema 9 on one long version-8 chain"
(cd "$W" && ROWS=1000,4380,20000,50000 cargo test -q --release -p solarpds-store --test review12_probe_migration -- --nocapture 2>&1) | grep 'rows in one chain'
echo
echo "== review12_probe_cost.rs (release): the lexicon check of the largest write"
(cd "$W" && cargo test -q --release -p solarpds-lexicon --test review12_probe_cost -- --nocapture 2>&1) | grep 'checked'

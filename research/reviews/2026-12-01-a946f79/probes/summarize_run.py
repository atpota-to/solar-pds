"""Summarizes workspace-run.log into test-failures.txt."""
import re
import sys

log_path, out_path = sys.argv[1], sys.argv[2]
lines = open(log_path, encoding="utf-8", errors="replace").read().splitlines()
out = [
    "# cargo test --workspace --no-fail-fast at a946f79, with the seven",
    "# review5 tests from ../tests added (full log: workspace-run.log)",
    "",
    "# Failed tests",
]
out += [l for l in lines if re.match(r"^test .* FAILED$", l)]
out += ["", "# Their messages"]
for i, l in enumerate(lines):
    if re.match(r"^thread '.*' .*panicked at", l):
        out.append(l)
        for m in lines[i + 1 : i + 4]:
            if m.startswith(("note:", "stack backtrace:")) or not m.strip():
                break
            out.append(m)
        out.append("")
passed = failed = 0
for l in lines:
    m = re.match(r"^test result: \w+\. (\d+) passed; (\d+) failed", l)
    if m:
        passed += int(m.group(1))
        failed += int(m.group(2))
out += ["# Totals", f"{passed} passed, {failed} failed in all"]
open(out_path, "w", encoding="utf-8").write("\n".join(out) + "\n")

"""A trial change to crates/cli/src/moving.rs, never kept: reactivate after a
stopped move-out only when the operation was not sent, or the directory
refused it with a 4xx or a 503; otherwise leave the account deactivated and
say why. It matches on error text and is no proposed patch. Used only to
check that review13_move_out_unsure.rs can pass, control included, together
with review12_move_out_directory_refuses.rs, moving_safely.rs and
review11_move_out_loses_writes.rs, under a fix of that shape.

    python3 -I trial-fix-move-out.py <worktree>/crates/cli/src/moving.rs
    (then restore the file)"""
import sys

p = sys.argv[1]
s = open(p).read()
s = s.replace(
    """    plc_directory::submit(directory, did, &op)?;
    let (kept, _) = current(directory, did)?;
    if canonical(&kept) != canonical(wanted) {
        return Err(format!(
            "the PLC directory took {did}'s operation, and gives back something else"
        ));
    }""",
    """    if let Err(e) = plc_directory::submit(directory, did, &op) {
        let refused = e.contains("refused") && (e.contains(": 4") || e.contains(": 503"));
        return Err(if refused { e } else { format!("UNSURE: {e}") });
    }
    let (kept, _) = current(directory, did).map_err(|e| format!("UNSURE: {e}"))?;
    if canonical(&kept) != canonical(wanted) {
        return Err(format!(
            "UNSURE: the PLC directory took {did}'s operation, and gives back something else"
        ));
    }""",
)
s = s.replace(
    """            if was_active {
                still_here(&store, directory, did, &state);
            }""",
    """            if was_active && !e.starts_with("UNSURE: ") {
                still_here(&store, directory, did, &state);
            } else if was_active {
                println!("{did} stays deactivated: the operation may be in the directory");
            }""",
)
open(p, "w").write(s)

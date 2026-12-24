//! What whoever moves is told of a space that both servers have something of, to
//! say which of the two is to stay: how much is here, and when each was last
//! changed. Which of them has what the other has not is not known here, or nobody
//! would be asked.

use super::same::{Repo, Side, never_came};
use solarpds_store::space::Settings;
use solarpds_store::{Account, Error, Store};
use solarpds_syntax::SpaceRef;

/// Where a repo stands, and when that was. One that a move has copied counts from
/// then on: its revision is of that time, at the server that it was copied to. So does
/// one that was renewed after a copy of the store was put back.
fn stands(repo: &Repo) -> String {
    let when = solarpds_repo::datetime(repo.rev.timestamp_micros());
    format!("at revision {} of {when}", repo.rev)
}

/// What is here of a space that the account has not deleted.
pub(super) fn what_is_here(
    store: &Store,
    account: &Account,
    space: SpaceRef<'_>,
    here: &Side,
) -> Result<String, String> {
    let fault = |e: Error| e.to_string();
    let head = store.space_head(account, space).map_err(fault)?;
    let mut said = match (here.repo, head) {
        (Some(repo), Some(head)) => {
            let size = store.space_size(&head, u64::MAX).map_err(fault)?;
            let known = store.space_same(account, space).map_err(fault)?;
            // The day of a renewal is not to pass for one on which something was written, and
            // nor is that of a move that stopped: a space that publishes who is in it has
            // that written in the repo here when the policy and the members come.
            let then = if head.is_untouched() {
                "copied here then, emptied, or given a new revision by `solarpds spaces renew`: \
                 what is in it is from before that"
            } else if known.is_some_and(|known| never_came(&known)) {
                "changed here then, or only given the policy and the members from elsewhere by a \
                 move that stopped part way: what is written in it may be from before that"
            } else {
                "last changed or copied here"
            };
            format!(
                "here there are {} records in it, {} ({then})",
                size.records,
                stands(&repo)
            )
        }
        _ => format!("here {} has no repo in it", account.did),
    };
    if let Some(hosted) = store.hosted_space(space).map_err(fault)?
        && here.is_live()
    {
        let mut members = 0u32;
        store
            .space_members(&hosted, None, &mut |_, _| {
                members += 1;
                true
            })
            .map_err(fault)?;
        said.push_str(&format!(", and {members} members"));
    }
    Ok(said)
}

/// What the server at this address has of it, where `here` is what is here.
pub(super) fn what_is_there(server: &str, did: &str, here: &Side, there: &Side) -> String {
    let mut said = match there.repo {
        Some(repo) if there.is_left_over() => format!(
            "{server} has what was written in it before it went on from there, {}",
            stands(&repo)
        ),
        Some(repo) if there.is_written() => format!(
            "{server} has a repo in it {} (last changed or copied there)",
            stands(&repo)
        ),
        _ if there.is_live() => format!("{server} has it with nothing of {did}'s in it"),
        _ => format!("{server} has nothing of it"),
    };
    if there.is_live() && here.settings != Settings::Deleted {
        said.push_str(if there.settings == here.settings {
            ", and the same policy and members"
        } else {
            ", and another policy or other members"
        });
        if there.repo.is_none() && here.is_written() {
            said.push_str(
                ", as where it was made anew there, or that server was put back to a copy from \
                 before anything was written in it",
            );
        }
    }
    said
}

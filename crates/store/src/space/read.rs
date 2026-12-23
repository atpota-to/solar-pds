//! Reading a repo in a space: its records, its log of operations, its blobs,
//! and which spaces an account has a repo in.
//!
//! Every read takes a [`SpaceHead`], so that its answer is of the repo that
//! head is of. Those that must agree are made inside one
//! [`Store::snapshot`] with the head.
//!
//! None of the bodies are here yet: each finds nothing.

use super::{SpaceHead, SpaceOp};
use crate::{Account, BlobInfo, Error, Store};
use solarpds_drisl::Cid;
use solarpds_syntax::{Nsid, Tid};

impl Store {
    /// The records of a repo in a space, or of one collection of it, by path:
    /// from the last to the first, or with `reverse` from the first to the
    /// last. `before` is the path of the record the last page ended with.
    ///
    /// `each` is given a record's path, its CID and its bytes, and ends the
    /// page by saying no.
    pub fn space_records(
        &self,
        head: &SpaceHead,
        collection: Option<Nsid<'_>>,
        before: Option<&str>,
        reverse: bool,
        each: &mut dyn FnMut(&str, &Cid, &[u8]) -> bool,
    ) -> Result<(), Error> {
        let _ = (head.rows, collection, before, reverse, each);
        Ok(())
    }

    /// The operations of a repo in a space after one of them, by its revision
    /// and position, or from the first there ever was; somebody who has only a
    /// revision has all of it, which is `(rev, u32::MAX)`.
    ///
    /// Says no, and gives none, if the log does not go back that far. It does
    /// not if `after` is less than `(floor, u32::MAX)`, or is not given and
    /// there is a floor: see `oplog`.
    pub fn space_ops(
        &self,
        head: &SpaceHead,
        after: Option<(Tid, u32)>,
        each: &mut dyn FnMut(SpaceOp) -> bool,
    ) -> Result<bool, Error> {
        let _ = (head.floor, after, each);
        Ok(false)
    }

    /// A blob that is here and that a record of this very repo names. No other
    /// is given: that the store has it for something else is nobody's business
    /// who may read only this.
    pub fn space_blob(&self, head: &SpaceHead, cid: &Cid) -> Result<Option<BlobInfo>, Error> {
        let _ = (head, cid);
        Ok(None)
    }

    /// The blobs the records of a repo in a space name, here or not, in order
    /// of CID, after one of them.
    pub fn space_blobs(
        &self,
        head: &SpaceHead,
        after: Option<&Cid>,
        each: &mut dyn FnMut(&Cid) -> bool,
    ) -> Result<(), Error> {
        let _ = (head, after, each);
        Ok(())
    }

    /// The spaces an account has a repo in, by their references, after one of
    /// them, and of one type if it is given.
    pub fn spaces_of(
        &self,
        account: &Account,
        kind: Option<Nsid<'_>>,
        after: Option<&str>,
        each: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), Error> {
        let _ = (account, kind, after, each);
        Ok(())
    }

    /// The blobs an account's records in spaces name that are not here, each
    /// with a space it is named in: what a move has still to copy.
    pub fn space_missing_blobs(
        &self,
        account: &Account,
        each: &mut dyn FnMut(&Cid, &str),
    ) -> Result<(), Error> {
        let _ = (account, each);
        Ok(())
    }
}

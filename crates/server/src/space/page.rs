//! One page of a long listing, as it is put together.
//!
//! A page ends when it has as many entries as were asked for, or is as long
//! as a page may get, whichever comes first. Then it says where the next one
//! starts, and only then: a reader that is given no cursor has all there is.

use crate::respond::{Failure, field, listing};

/// About how many bytes a page may come to. A page has one entry at least,
/// so one with a large record is as long as that and no longer. A listing is
/// put together with the store in hand and is in memory whole until the last
/// of it has gone, and there may be some dozens at a time.
pub(super) const PAGE_BYTES: usize = 256 * 1024;

/// A page of a listing.
pub(super) struct Page {
    /// The answer's body so far: an object with its first field open.
    body: Vec<u8>,
    /// How many entries were asked for.
    limit: u64,
    /// How many there are.
    count: u64,
    /// Where the page after the last entry starts.
    last: String,
    /// Whether there may be more behind it.
    more: bool,
    /// What went wrong with an entry, if anything did.
    broken: Option<Failure>,
}

impl Page {
    /// An empty page of at most `limit` entries, in the field `name` of the
    /// answer.
    pub(super) fn new(name: &str, limit: u64) -> Page {
        let mut body = listing(b"{\"");
        body.extend_from_slice(name.as_bytes());
        body.extend_from_slice(b"\":[");
        Page {
            body,
            limit,
            count: 0,
            last: String::new(),
            more: false,
            broken: None,
        }
    }

    /// Adds the entry that `write` writes, after which the next page would
    /// start at `cursor`. Says whether there is room for another. If there
    /// was none for this one, it is not on the page, and is the first of the
    /// next.
    pub(super) fn add(
        &mut self,
        cursor: String,
        write: impl FnOnce(&mut Vec<u8>) -> Result<(), Failure>,
    ) -> bool {
        let before = self.body.len();
        if self.count > 0 {
            self.body.push(b',');
        }
        if let Err(why) = write(&mut self.body) {
            self.broken = Some(why);
            return false;
        }
        let long = self.body.len() > PAGE_BYTES;
        if long && self.count > 0 {
            self.body.truncate(before);
            self.more = true;
            return false;
        }
        self.count += 1;
        self.last = cursor;
        self.more = long || self.count >= self.limit;
        !self.more
    }

    /// The body, but for the brace that closes it, with the cursor in it if
    /// there may be more.
    pub(super) fn end(mut self) -> Result<Vec<u8>, Failure> {
        if let Some(why) = self.broken {
            return Err(why);
        }
        self.body.push(b']');
        if self.more {
            self.body.push(b',');
            field(&mut self.body, "cursor", &self.last);
        }
        Ok(self.body)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::respond::internal;

    /// A page of `limit` that is offered entries of these lengths, each in
    /// turn for as long as it takes them, and how many it was offered.
    fn page(limit: u64, lengths: &[usize]) -> (String, usize) {
        let mut page = Page::new("x", limit);
        let mut offered = 0;
        for (i, length) in lengths.iter().enumerate() {
            offered += 1;
            let entry = vec![b'7'; *length];
            if !page.add(i.to_string(), |out| {
                out.extend_from_slice(&entry);
                Ok(())
            }) {
                break;
            }
        }
        (String::from_utf8(page.end().unwrap()).unwrap(), offered)
    }

    #[test]
    fn a_page_has_a_cursor_if_it_is_full_and_none_if_it_is_not() {
        assert_eq!(page(3, &[]), ("{\"x\":[]".into(), 0));
        assert_eq!(page(3, &[1, 1]), ("{\"x\":[7,7]".into(), 2));
        let full = "{\"x\":[7,7,7],\"cursor\":\"2\"";
        assert_eq!(page(3, &[1, 1, 1]), (full.into(), 3));
        assert_eq!(page(3, &[1, 1, 1, 1]), (full.into(), 3));
    }

    #[test]
    fn a_page_is_cut_before_the_entry_that_would_make_it_too_long_and_says_so() {
        let (body, offered) = page(100, &[PAGE_BYTES / 2, PAGE_BYTES / 3, PAGE_BYTES / 2, 1]);
        assert_eq!(offered, 3);
        assert!(body.len() < PAGE_BYTES + 64, "{}", body.len());
        assert!(body.ends_with("7],\"cursor\":\"1\""));
        // One that is too long by itself is a page of its own.
        let (body, offered) = page(100, &[2 * PAGE_BYTES, 1]);
        assert_eq!(offered, 1);
        assert!(body.ends_with("7],\"cursor\":\"0\""));
        let (body, offered) = page(100, &[1, 2 * PAGE_BYTES, 1]);
        assert_eq!((body.as_str(), offered), ("{\"x\":[7],\"cursor\":\"0\"", 2));
    }

    #[test]
    fn an_entry_that_cannot_be_written_spoils_the_page() {
        let mut page = Page::new("x", 9);
        assert!(!page.add("a".into(), |_| Err(internal("a test"))));
        assert_eq!(page.end().unwrap_err().status, 500);
    }
}

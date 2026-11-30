//! Trees and nodes that must be refused, each built by hand.
//!
//! The other tests show that what the tree code writes is accepted. These
//! show that what it would never write is not.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::key_on_layer;
use solarpds_drisl::{Cid, Encoder, ErrorKind};
use solarpds_mst::{
    Entry, Error, MAX_KEY_LEN, MemoryStore, Node, NodeError, Tree, Visit, WalkOptions, get, walk,
};

fn value() -> Cid {
    Cid::of_drisl(b"record")
}

fn entry(key: &[u8], right: Option<Cid>) -> Entry {
    Entry {
        key: key.to_vec(),
        value: value(),
        right,
    }
}

fn put(store: &mut MemoryStore, node: &Node) -> Cid {
    let mut buf = Vec::new();
    let cid = node.encode_with_cid(&mut buf);
    store.put(cid, buf);
    cid
}

fn check(store: &mut MemoryStore, root: &Cid) -> Result<usize, Error<std::convert::Infallible>> {
    let mut leaves = 0;
    walk(store, root, WalkOptions::default(), |v| {
        if matches!(v, Visit::Leaf { .. }) {
            leaves += 1;
        }
        true
    })?;
    Ok(leaves)
}

/// Keys named so they sort a < m < n < z, each on a chosen layer: a on layer
/// 0, m on layer 1, z on layer 0, another m on layer 2, and n on layer 0.
fn keys() -> [Vec<u8>; 5] {
    let mut n = 0;
    [("a", 0), ("m", 1), ("z", 0), ("m", 2), ("n", 0)]
        .map(|(prefix, layer)| key_on_layer(prefix, layer, &mut n))
}

#[test]
fn a_well_formed_tree_built_by_hand_passes() {
    let [a0, m1, z0, m2, _] = keys();
    let mut store = MemoryStore::new();
    let left = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, None)],
        },
    );
    let right = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&z0, None)],
        },
    );
    let root = put(
        &mut store,
        &Node {
            left: Some(left),
            entries: vec![entry(&m1, Some(right))],
        },
    );
    assert_eq!(check(&mut store, &root).unwrap(), 3);

    // A key two layers above its neighbours, with a pass-through node between.
    let pass = put(
        &mut store,
        &Node {
            left: Some(left),
            entries: vec![],
        },
    );
    let tall = put(
        &mut store,
        &Node {
            left: Some(pass),
            entries: vec![entry(&m2, None)],
        },
    );
    assert_eq!(check(&mut store, &tall).unwrap(), 2);

    // The empty tree.
    let empty = put(&mut store, &Node::default());
    assert_eq!(check(&mut store, &empty).unwrap(), 0);
}

#[test]
fn keys_on_the_wrong_layer() {
    let [a0, m1, z0, m2, n0] = keys();
    let mut store = MemoryStore::new();

    // A layer 0 key sitting in a layer 1 node, after the first key and as it.
    let mixed = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&m1, None), entry(&z0, None)],
        },
    );
    assert_eq!(check(&mut store, &mixed), Err(Error::WrongLayer(mixed)));

    // A child two layers below its parent with nothing in between.
    let low = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, None)],
        },
    );
    let skipping = put(
        &mut store,
        &Node {
            left: Some(low),
            entries: vec![entry(&m2, None)],
        },
    );
    assert_eq!(check(&mut store, &skipping), Err(Error::WrongLayer(low)));

    // A child on the same layer as its parent.
    let peer = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&n0, None)],
        },
    );
    let flat = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, Some(peer))],
        },
    );
    assert_eq!(check(&mut store, &flat), Err(Error::WrongLayer(flat)));

    // The write path reads only the nodes on its way, and refuses these
    // shapes when it meets them.
    let mut counter = 1000;
    let b0 = key_on_layer("b", 0, &mut counter);
    let mut tree = Tree::open(skipping);
    assert_eq!(
        tree.insert(&mut store, &b0, value()),
        Err(Error::WrongLayer(low))
    );
    let mut tree = Tree::open(flat);
    assert_eq!(tree.remove(&mut store, &n0), Err(Error::WrongLayer(flat)));
    // A write that never goes near the bad node does not see it. Only a full
    // walk finds every fault, which is why imports get one.
    let mut tree = Tree::open(skipping);
    assert_eq!(tree.insert(&mut store, &n0, value()), Ok(None));
}

#[test]
fn empty_nodes_where_they_may_not_be() {
    let [a0, m1, _, m2, _] = keys();
    let mut store = MemoryStore::new();
    let leaf = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, None)],
        },
    );
    let pass = put(
        &mut store,
        &Node {
            left: Some(leaf),
            entries: vec![],
        },
    );
    let empty = put(&mut store, &Node::default());

    // A root that only passes through.
    assert_eq!(check(&mut store, &pass), Err(Error::EmptyNode(pass)));
    assert_eq!(
        Tree::open(pass).get(&mut store, &a0),
        Err(Error::EmptyNode(pass))
    );

    // An empty node anywhere below the root.
    let holds_empty = put(
        &mut store,
        &Node {
            left: Some(empty),
            entries: vec![entry(&m1, None)],
        },
    );
    assert_eq!(
        check(&mut store, &holds_empty),
        Err(Error::EmptyNode(empty))
    );
    assert_eq!(
        Tree::open(holds_empty).insert(&mut store, &a0, value()),
        Err(Error::EmptyNode(empty))
    );

    // A pass-through that leads to an empty node.
    let pass_to_empty = put(
        &mut store,
        &Node {
            left: Some(empty),
            entries: vec![],
        },
    );
    let tall = put(
        &mut store,
        &Node {
            left: Some(pass_to_empty),
            entries: vec![entry(&m2, None)],
        },
    );
    assert_eq!(check(&mut store, &tall), Err(Error::EmptyNode(empty)));

    // A pass-through on the bottom layer, which has nothing to pass to.
    let bottom_pass = put(
        &mut store,
        &Node {
            left: Some(leaf),
            entries: vec![],
        },
    );
    let over = put(
        &mut store,
        &Node {
            left: Some(bottom_pass),
            entries: vec![entry(&m1, None)],
        },
    );
    assert_eq!(
        check(&mut store, &over),
        Err(Error::WrongLayer(bottom_pass))
    );
}

#[test]
fn keys_out_of_order_across_nodes() {
    let [a0, m1, z0, _, _] = keys();
    let mut store = MemoryStore::new();
    let low = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, None)],
        },
    );
    let high = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&z0, None)],
        },
    );

    // A key in the left subtree that belongs after the parent's key.
    let bad_left = put(
        &mut store,
        &Node {
            left: Some(high),
            entries: vec![entry(&m1, None)],
        },
    );
    assert_eq!(check(&mut store, &bad_left), Err(Error::KeyOrder(bad_left)));
    // A key in the right subtree that belongs before it.
    let bad_right = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&m1, Some(low))],
        },
    );
    assert_eq!(check(&mut store, &bad_right), Err(Error::KeyOrder(low)));
    // The same key on both sides of a parent.
    let twice = put(
        &mut store,
        &Node {
            left: Some(low),
            entries: vec![entry(&m1, Some(low))],
        },
    );
    assert!(check(&mut store, &twice).is_err());
}

/// Reading one node at a time cannot tell that two subtrees are the wrong
/// way round. Joining them can, and must not write the result.
#[test]
fn joining_misordered_subtrees_is_refused() {
    let [a0, m1, z0, _, _] = keys();
    let mut store = MemoryStore::new();
    let low = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, None)],
        },
    );
    let high = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&z0, None)],
        },
    );
    // The high keys on the left of m1 and the low keys on its right.
    let crossed = put(
        &mut store,
        &Node {
            left: Some(high),
            entries: vec![entry(&m1, Some(low))],
        },
    );
    assert!(check(&mut store, &crossed).is_err());

    let mut tree = Tree::open(crossed);
    assert_eq!(tree.remove(&mut store, &m1), Err(Error::Internal));
    assert!(tree.flush().is_none());

    // The same shape the right way round joins into one sorted node.
    let straight = put(
        &mut store,
        &Node {
            left: Some(low),
            entries: vec![entry(&m1, Some(high))],
        },
    );
    let mut tree = Tree::open(straight);
    assert_eq!(tree.remove(&mut store, &m1), Ok(Some(value())));
    let diff = tree.flush().unwrap();
    let joined =
        Node::decode(&diff.added.iter().find(|(c, _)| *c == diff.root).unwrap().1).unwrap();
    assert_eq!(joined.entries.len(), 2);
}

#[test]
fn missing_and_altered_blocks() {
    let [a0, m1, z0, _, _] = keys();
    let mut store = MemoryStore::new();
    let left = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, None)],
        },
    );
    let other = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&z0, None)],
        },
    );
    let root = put(
        &mut store,
        &Node {
            left: Some(left),
            entries: vec![entry(&m1, None)],
        },
    );

    // Swap the left node's bytes for another valid node's.
    let swapped = store.bytes(&other).unwrap().to_vec();
    let honest = store.bytes(&left).unwrap().to_vec();
    store.put(left, swapped);
    assert_eq!(check(&mut store, &root), Err(Error::HashMismatch(left)));
    // With hash checks off the walk trusts the store, and catches the swap
    // only because the keys are now out of order.
    let trusting = walk(
        &mut store,
        &root,
        WalkOptions {
            check_hashes: false,
        },
        |_| true,
    );
    assert_eq!(trusting, Err(Error::KeyOrder(root)));

    store.put(left, honest);
    assert_eq!(check(&mut store, &root).unwrap(), 2);
    store.remove(&left);
    assert_eq!(check(&mut store, &root), Err(Error::MissingNode(left)));
    assert_eq!(get(&mut store, &root, &a0), Err(Error::MissingNode(left)));
    // A key that does not need the missing node is still found.
    assert_eq!(get(&mut store, &root, &m1), Ok(Some(value())));

    // Bytes that are not a node at all.
    let junk = Cid::of_drisl(b"\x01");
    store.put(junk, vec![0x01]);
    assert!(
        matches!(check(&mut store, &junk), Err(Error::Node(c, NodeError::Encoding(_))) if c == junk)
    );
}

#[test]
fn a_visitor_can_stop_the_walk() {
    let [a0, m1, _, _, _] = keys();
    let mut store = MemoryStore::new();
    let left = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, None)],
        },
    );
    let root = put(
        &mut store,
        &Node {
            left: Some(left),
            entries: vec![entry(&m1, None)],
        },
    );
    let mut seen = 0;
    let stopped = walk(&mut store, &root, WalkOptions::default(), |_| {
        seen += 1;
        seen < 2
    });
    assert_eq!(stopped, Err(Error::Stopped));
    assert_eq!(seen, 2);
    // Stopping on a leaf works the same way.
    let stopped = walk(&mut store, &root, WalkOptions::default(), |v| {
        !matches!(v, Visit::Leaf { .. })
    });
    assert_eq!(stopped, Err(Error::Stopped));
}

#[test]
fn a_tree_that_failed_refuses_further_use() {
    let [a0, m1, z0, _, _] = keys();
    let mut store = MemoryStore::new();
    let left = put(
        &mut store,
        &Node {
            left: None,
            entries: vec![entry(&a0, None)],
        },
    );
    let root = put(
        &mut store,
        &Node {
            left: Some(left),
            entries: vec![entry(&m1, None)],
        },
    );
    store.remove(&left);

    let mut tree = Tree::open(root);
    assert_eq!(tree.remove(&mut store, &a0), Err(Error::MissingNode(left)));
    // Whatever is asked next, even things that would not need the missing node.
    assert_eq!(tree.get(&mut store, &m1), Err(Error::Failed));
    assert_eq!(tree.insert(&mut store, &z0, value()), Err(Error::Failed));
    assert_eq!(tree.remove(&mut store, &m1), Err(Error::Failed));
    assert!(tree.flush().is_none());

    // A tree that was only asked for bad keys has not failed.
    let mut tree = Tree::empty();
    assert_eq!(
        tree.insert(&mut store, b"", value()),
        Err(Error::InvalidKey)
    );
    assert_eq!(
        tree.insert(&mut store, &vec![b'k'; MAX_KEY_LEN + 1], value()),
        Err(Error::InvalidKey)
    );
    assert_eq!(
        tree.insert(&mut store, &vec![b'k'; MAX_KEY_LEN], value()),
        Ok(None)
    );
    assert!(tree.flush().is_some());
}

/// Writes a node by hand, so fields can be wrong in ways `Node` cannot express.
fn raw_node(write: impl FnOnce(&mut Encoder<'_>)) -> Vec<u8> {
    let mut out = Vec::new();
    write(&mut Encoder::new(&mut out));
    out
}

fn raw_entry(e: &mut Encoder<'_>, suffix: &[u8], prefix: i64, right: Option<&Cid>, v: &Cid) {
    e.map(4).text("k").bytes(suffix).text("p").int(prefix);
    e.text("t").cid_or_null(right).text("v").cid(v);
}

#[test]
fn nodes_that_must_not_decode() {
    let v = value();
    let raw = Cid::of_raw(b"blob");
    let decode = |bytes: Vec<u8>| Node::decode(&bytes);

    // The baseline: two keys sharing a prefix.
    let good = raw_node(|e| {
        e.map(2).text("e").array(2);
        raw_entry(e, b"abc", 0, None, &v);
        raw_entry(e, b"d", 2, None, &v);
        e.text("l").null();
    });
    let node = decode(good.clone()).unwrap();
    assert_eq!(node.entries[1].key, b"abd");
    let mut again = Vec::new();
    node.encode(&mut again);
    assert_eq!(again, good);

    // Fields: one missing, one extra, one misnamed, the wrong container.
    let no_left = raw_node(|e| {
        e.map(1).text("e").array(0);
    });
    assert_eq!(decode(no_left), Err(NodeError::Fields));
    let extra = raw_node(|e| {
        e.map(3)
            .text("e")
            .array(0)
            .text("l")
            .null()
            .text("x")
            .null();
    });
    assert_eq!(decode(extra), Err(NodeError::Fields));
    let misnamed = raw_node(|e| {
        e.map(2).text("e").array(0).text("r").null();
    });
    assert_eq!(decode(misnamed), Err(NodeError::Fields));
    let entry_missing_t = raw_node(|e| {
        e.map(2).text("e").array(1);
        e.map(3)
            .text("k")
            .bytes(b"a")
            .text("p")
            .int(0)
            .text("v")
            .cid(&v);
        e.text("l").null();
    });
    assert_eq!(decode(entry_missing_t), Err(NodeError::Fields));
    assert!(matches!(decode(raw_node(|e| {
        e.array(0);
    })), Err(NodeError::Encoding(e)) if e.kind == ErrorKind::UnexpectedType));

    // Fields in the wrong order: "l" before "e".
    let unordered = raw_node(|e| {
        e.map(2).text("l").null().text("e").array(0);
    });
    assert!(decode(unordered).is_err());

    // Prefix lengths: not zero on the first key, longer than the previous
    // key, negative, and shorter than what the keys really share.
    let cases: [(&[u8], i64, &[u8], i64); 4] = [
        (b"abc", 1, b"d", 0),
        (b"abc", 0, b"d", 4),
        (b"abc", 0, b"d", -1),
        (b"abc", 0, b"bd", 1),
    ];
    for (k1, p1, k2, p2) in cases {
        let bytes = raw_node(|e| {
            e.map(2).text("e").array(2);
            raw_entry(e, k1, p1, None, &v);
            raw_entry(e, k2, p2, None, &v);
            e.text("l").null();
        });
        assert_eq!(
            decode(bytes),
            Err(NodeError::Prefix),
            "{k1:?} {p1} {k2:?} {p2}"
        );
    }

    // Keys out of order, and the same key twice.
    for (k2, p2) in [(&b"abb"[..], 0), (&b""[..], 3), (&b"ab"[..], 0)] {
        let bytes = raw_node(|e| {
            e.map(2).text("e").array(2);
            raw_entry(e, b"abc", 0, None, &v);
            raw_entry(e, k2, p2, None, &v);
            e.text("l").null();
        });
        assert_eq!(decode(bytes), Err(NodeError::KeyOrder), "{k2:?} {p2}");
    }

    // An empty key, and keys at and over the length limit.
    let with_key = |len: usize| {
        raw_node(|e| {
            e.map(2).text("e").array(1);
            raw_entry(e, &vec![b'k'; len], 0, None, &v);
            e.text("l").null();
        })
    };
    assert_eq!(decode(with_key(0)), Err(NodeError::KeyLength));
    assert!(decode(with_key(1)).is_ok());
    assert!(decode(with_key(MAX_KEY_LEN)).is_ok());
    assert_eq!(decode(with_key(MAX_KEY_LEN + 1)), Err(NodeError::KeyLength));

    // Links to other nodes must point at DRISL, on the left and on the right.
    let raw_left = raw_node(|e| {
        e.map(2).text("e").array(0).text("l").cid(&raw);
    });
    assert_eq!(decode(raw_left), Err(NodeError::LinkCodec));
    let raw_right = raw_node(|e| {
        e.map(2).text("e").array(1);
        raw_entry(e, b"a", 0, Some(&raw), &v);
        e.text("l").null();
    });
    assert_eq!(decode(raw_right), Err(NodeError::LinkCodec));
    // A record may be named by a raw link: those are kept exactly as given.
    let raw_value = raw_node(|e| {
        e.map(2).text("e").array(1);
        raw_entry(e, b"a", 0, None, &raw);
        e.text("l").null();
    });
    assert_eq!(decode(raw_value).unwrap().entries[0].value, raw);

    // Wrong types for each field, and bytes after the end.
    let text_key = raw_node(|e| {
        e.map(2).text("e").array(1);
        e.map(4)
            .text("k")
            .text("a")
            .text("p")
            .int(0)
            .text("t")
            .null()
            .text("v")
            .cid(&v);
        e.text("l").null();
    });
    assert!(matches!(decode(text_key), Err(NodeError::Encoding(_))));
    let null_value = raw_node(|e| {
        e.map(2).text("e").array(1);
        e.map(4)
            .text("k")
            .bytes(b"a")
            .text("p")
            .int(0)
            .text("t")
            .null()
            .text("v")
            .null();
        e.text("l").null();
    });
    assert!(matches!(decode(null_value), Err(NodeError::Encoding(_))));
    let mut trailing = good;
    trailing.push(0xf6);
    assert!(
        matches!(decode(trailing), Err(NodeError::Encoding(e)) if e.kind == ErrorKind::TrailingBytes)
    );
}

#[test]
fn errors_say_something() {
    let cid = value();
    let messages = [
        Error::<std::convert::Infallible>::MissingNode(cid).to_string(),
        Error::<std::convert::Infallible>::HashMismatch(cid).to_string(),
        Error::<std::convert::Infallible>::Node(cid, NodeError::Fields).to_string(),
        Error::<std::convert::Infallible>::WrongLayer(cid).to_string(),
        Error::<std::convert::Infallible>::EmptyNode(cid).to_string(),
        Error::<std::convert::Infallible>::KeyOrder(cid).to_string(),
        Error::<std::convert::Infallible>::InvalidKey.to_string(),
        Error::<std::convert::Infallible>::Stopped.to_string(),
        Error::<std::convert::Infallible>::Failed.to_string(),
        Error::<std::convert::Infallible>::Internal.to_string(),
        NodeError::Fields.to_string(),
        NodeError::LinkCodec.to_string(),
        NodeError::Prefix.to_string(),
        NodeError::KeyLength.to_string(),
        NodeError::KeyOrder.to_string(),
    ];
    for (i, m) in messages.iter().enumerate() {
        assert!(m.len() > 10, "message {i} is too short to help: {m:?}");
        assert_eq!(
            messages.iter().filter(|other| *other == m).count(),
            1,
            "message {i} is not unique"
        );
    }
    // Errors about a node name it.
    assert!(messages[0].contains(&cid.to_string()));
}

/// A node may hold only so many keys. Without the limit one block could claim
/// tens of thousands and cost tens of megabytes once decoded.
#[test]
fn nodes_have_a_width_limit() {
    use solarpds_mst::MAX_NODE_ENTRIES;
    let v = value();
    let node_of = |count: usize| {
        raw_node(|e| {
            e.map(2).text("e").array(count);
            for i in 0..count {
                // Keys k00000, k00001 and so on. Each is written as what it
                // does not share with the one before, as a real node is.
                let key = format!("k{i:05}");
                let prev = if i == 0 {
                    String::new()
                } else {
                    format!("k{:05}", i - 1)
                };
                let shared = prev
                    .bytes()
                    .zip(key.bytes())
                    .take_while(|(a, b)| a == b)
                    .count();
                raw_entry(e, &key.as_bytes()[shared..], shared as i64, None, &v);
            }
            e.text("l").null();
        })
    };
    assert_eq!(
        Node::decode(&node_of(MAX_NODE_ENTRIES))
            .unwrap()
            .entries
            .len(),
        MAX_NODE_ENTRIES
    );
    assert_eq!(
        Node::decode(&node_of(MAX_NODE_ENTRIES + 1)),
        Err(NodeError::TooManyEntries)
    );
    // The count is refused as soon as it is read, before anything is set
    // aside for it. The padding is there so the claim is one the input is
    // long enough to back.
    let mut claims_many = raw_node(|e| {
        e.map(2).text("e").array(1_000_000);
    });
    claims_many.resize(claims_many.len() + 1_000_000, 0);
    assert_eq!(Node::decode(&claims_many), Err(NodeError::TooManyEntries));
}

/// The tree's own writes keep to the same limit, since a node it wrote wider
/// could never be read back.
#[test]
fn the_tree_never_writes_a_node_wider_than_it_can_read() {
    use solarpds_mst::MAX_NODE_ENTRIES;
    let mut n = 0;
    // Keys that all land on the bottom layer, so they pile into one node.
    let keys: Vec<Vec<u8>> = (0..MAX_NODE_ENTRIES + 1)
        .map(|_| key_on_layer("w", 0, &mut n))
        .collect();
    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    for key in &keys[..MAX_NODE_ENTRIES] {
        assert_eq!(tree.insert(&mut store, key, value()), Ok(None));
    }
    let full = tree.flush().unwrap();
    assert_eq!(full.added.len(), 1);
    assert_eq!(
        Node::decode(&full.added[0].1).unwrap().entries.len(),
        MAX_NODE_ENTRIES
    );
    // One more is refused, and the tree is not left half changed.
    assert_eq!(
        tree.insert(&mut store, &keys[MAX_NODE_ENTRIES], value()),
        Err(Error::NodeTooWide)
    );
    assert!(tree.flush().is_none());

    // Two nodes that are each within the limit, held apart by one key on the
    // layer above. Taking that key away would join them into one too wide.
    let mut n = 0;
    let mut bottom: Vec<Vec<u8>> = (0..300).map(|_| key_on_layer("w", 0, &mut n)).collect();
    bottom.sort();
    let middle = bottom[150].clone();
    // A separator on layer 1 that sorts between the two halves.
    let mut m = 0;
    let separator = loop {
        m += 1;
        let mut key = middle.clone();
        key.extend_from_slice(format!("~{m}").as_bytes());
        if solarpds_mst::key_layer(&key) == 1 && key > middle && key < bottom[151] {
            break key;
        }
    };
    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    // The separator goes in first, so the two halves never share a node.
    for key in [&separator].into_iter().chain(bottom.iter()) {
        tree.insert(&mut store, key, value()).unwrap();
    }
    let diff = tree.flush().unwrap();
    for (cid, bytes) in diff.added {
        store.put(cid, bytes);
    }
    assert_eq!(check(&mut store, &diff.root).unwrap(), 301);
    let mut tree = Tree::open(diff.root);
    assert_eq!(tree.remove(&mut store, &separator), Err(Error::NodeTooWide));
    assert!(tree.flush().is_none());
    // Any other key can still be removed.
    let mut tree = Tree::open(diff.root);
    assert_eq!(tree.remove(&mut store, &bottom[0]), Ok(Some(value())));
}

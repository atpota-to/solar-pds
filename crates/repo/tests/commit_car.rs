//! Commits and CAR files: round trips, strictness, and tampering.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_drisl::{Cid, Encoder, ErrorKind, Value, validate};
use solarpds_repo::{
    CarError, CarReader, Commit, CommitError, Curve, SigningKey, write_block, write_header,
};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[9u8; 32]).unwrap()
}

fn sample() -> Commit {
    let rev = Tid::from_parts(1_700_000_000_000_000, 3).unwrap();
    Commit::sign(
        "did:plc:ewvi7nxzyoun6zhxrhs64oiz",
        rev,
        Cid::of_drisl(b"tree"),
        None,
        &key(),
    )
}

fn encoded(c: &Commit) -> Vec<u8> {
    let mut out = Vec::new();
    c.encode(&mut out);
    out
}

#[test]
fn commit_round_trip_and_signature() {
    let commit = sample();
    let bytes = encoded(&commit);
    validate(&bytes).unwrap();
    assert_eq!(Commit::decode(&bytes).unwrap(), commit);
    commit.verify(&key().public()).unwrap();

    // The field order on the wire is the canonical one.
    let Value::Map(map) = Value::decode(&bytes).unwrap() else {
        panic!("not a map")
    };
    let keys: Vec<&str> = map.keys().map(|k| k.0.as_str()).collect();
    assert_eq!(keys, ["did", "rev", "sig", "data", "prev", "version"]);

    // With a previous commit set.
    let with_prev = Commit::sign(
        &commit.did,
        commit.rev,
        commit.data,
        Some(Cid::of_drisl(b"p")),
        &key(),
    );
    assert_eq!(Commit::decode(&encoded(&with_prev)).unwrap(), with_prev);
    with_prev.verify(&key().public()).unwrap();
    assert_ne!(with_prev.sig, commit.sig);

    // P-256 works the same way.
    let p = SigningKey::from_bytes(Curve::P256, &[5u8; 32]).unwrap();
    let c = Commit::sign(&commit.did, commit.rev, commit.data, None, &p);
    c.verify(&p.public()).unwrap();
    assert!(c.verify(&key().public()).is_err());
}

#[test]
fn any_change_to_a_commit_breaks_its_signature() {
    let commit = sample();
    let public = key().public();
    let mut c = commit.clone();
    c.did = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".into();
    assert!(c.verify(&public).is_err());
    let mut c = commit.clone();
    c.rev = Tid::from_parts(1_700_000_000_000_001, 3).unwrap();
    assert!(c.verify(&public).is_err());
    let mut c = commit.clone();
    c.data = Cid::of_drisl(b"other tree");
    assert!(c.verify(&public).is_err());
    let mut c = commit.clone();
    c.prev = Some(commit.data);
    assert!(c.verify(&public).is_err());
    // Any single bit of the signature.
    let mut rng = Rng::new(11);
    for _ in 0..64 {
        let mut c = commit.clone();
        let at = rng.index(c.sig.len());
        c.sig[at] ^= 1 << rng.below(8);
        assert!(c.verify(&public).is_err());
    }
    let mut c = commit.clone();
    c.sig.push(0);
    assert!(c.verify(&public).is_err());
    let mut c = commit;
    c.sig.clear();
    assert!(c.verify(&public).is_err());
}

/// A field name and something that writes its value.
type Field<'a> = (&'a str, &'a dyn Fn(&mut Encoder<'_>));

/// Writes a commit-like map by hand, to make the shapes the decoder must refuse.
fn handmade(fields: &[Field<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = Encoder::new(&mut out);
    e.map(fields.len());
    for (name, write) in fields {
        e.text(name);
        write(&mut e);
    }
    out
}

#[test]
fn commits_that_must_not_decode() {
    let good = sample();
    let data = good.data;
    let did: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.text("did:plc:ewvi7nxzyoun6zhxrhs64oiz");
    };
    let rev: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.text("3jzfcijpj2z2a");
    };
    let sig: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.bytes(&[1; 64]);
    };
    let tree: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.cid(&data);
    };
    let null: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.null();
    };
    let v3: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.int(3);
    };
    let ok = handmade(&[
        ("did", did),
        ("rev", rev),
        ("sig", sig),
        ("data", tree),
        ("prev", null),
        ("version", v3),
    ]);
    assert!(Commit::decode(&ok).is_ok());

    let case = |fields: &[Field<'_>]| Commit::decode(&handmade(fields)).unwrap_err();

    // Version 2, and a version that is not a number.
    let v2: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.int(2);
    };
    assert_eq!(
        case(&[
            ("did", did),
            ("rev", rev),
            ("sig", sig),
            ("data", tree),
            ("prev", null),
            ("version", v2)
        ]),
        CommitError::Version
    );
    // The prev field left out, as early version 3 commits did.
    assert_eq!(
        case(&[
            ("did", did),
            ("rev", rev),
            ("sig", sig),
            ("data", tree),
            ("version", v3)
        ]),
        CommitError::Fields
    );
    // An unsigned commit.
    assert_eq!(
        case(&[
            ("did", did),
            ("rev", rev),
            ("data", tree),
            ("prev", null),
            ("version", v3)
        ]),
        CommitError::Fields
    );
    // An extra field the signature would not cover.
    let extra = case(&[
        ("did", did),
        ("rev", rev),
        ("sig", sig),
        ("data", tree),
        ("prev", null),
        ("extra", v3),
        ("version", v3),
    ]);
    assert_eq!(extra, CommitError::Fields);
    // A DID that is not one, and a revision that is not a TID.
    let bad_did: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.text("alice.example.com");
    };
    assert_eq!(
        case(&[
            ("did", bad_did),
            ("rev", rev),
            ("sig", sig),
            ("data", tree),
            ("prev", null),
            ("version", v3)
        ]),
        CommitError::Did
    );
    let bad_rev: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.text("2024-01-01");
    };
    assert_eq!(
        case(&[
            ("did", did),
            ("rev", bad_rev),
            ("sig", sig),
            ("data", tree),
            ("prev", null),
            ("version", v3)
        ]),
        CommitError::Rev
    );
    // A tree link that points at raw bytes.
    let raw = Cid::of_raw(b"blob");
    let raw_link: &dyn Fn(&mut Encoder<'_>) = &|e| {
        e.cid(&raw);
    };
    assert_eq!(
        case(&[
            ("did", did),
            ("rev", rev),
            ("sig", sig),
            ("data", raw_link),
            ("prev", null),
            ("version", v3)
        ]),
        CommitError::LinkCodec
    );
    // Fields in a non-canonical order.
    let unordered = case(&[
        ("rev", rev),
        ("did", did),
        ("sig", sig),
        ("data", tree),
        ("prev", null),
        ("version", v3),
    ]);
    assert!(matches!(
        unordered,
        CommitError::Fields | CommitError::Encoding(_)
    ));
    // A signature that is not 64 bytes, which no key could have made.
    for len in [0usize, 63, 65, 4096] {
        let wrong: &dyn Fn(&mut Encoder<'_>) = &|e| {
            e.bytes(&vec![1; len]);
        };
        assert_eq!(
            case(&[
                ("did", did),
                ("rev", rev),
                ("sig", wrong),
                ("data", tree),
                ("prev", null),
                ("version", v3)
            ]),
            CommitError::SignatureLength,
            "{len}"
        );
    }
    // Trailing bytes.
    let mut trailing = ok.clone();
    trailing.push(0);
    assert!(
        matches!(Commit::decode(&trailing), Err(CommitError::Encoding(e)) if e.kind == ErrorKind::TrailingBytes)
    );
}

#[test]
fn car_round_trip() {
    let mut rng = Rng::new(3);
    let blocks: Vec<(Cid, Vec<u8>)> = (0..50)
        .map(|i| {
            let len = if i == 7 { 0 } else { rng.index(400) };
            let data = rng.bytes(len);
            (Cid::of_drisl(&data), data)
        })
        .collect();
    let root = blocks[0].0;
    let mut car = Vec::new();
    write_header(&mut car, &root);
    for (cid, data) in &blocks {
        assert!(write_block(&mut car, cid, data));
    }

    let reader = CarReader::new(&car).unwrap();
    assert_eq!(reader.roots(), &[root]);
    let read: Vec<(Cid, Vec<u8>)> = reader
        .map(|b| b.map(|(c, d)| (c, d.to_vec())).unwrap())
        .collect();
    assert_eq!(read, blocks);

    // The header is the same bytes other implementations write for one root.
    assert_eq!(car[0], 0x3a);
    assert_eq!(&car[1..9], b"\xa2eroots\x81");

    // A file with only a header has no blocks.
    let mut empty = Vec::new();
    write_header(&mut empty, &root);
    assert_eq!(CarReader::new(&empty).unwrap().count(), 0);
}

#[test]
fn cars_that_must_not_read() {
    let root = Cid::of_drisl(b"x");
    let mut car = Vec::new();
    write_header(&mut car, &root);
    write_block(&mut car, &root, b"x");

    assert_eq!(CarReader::new(&[]).unwrap_err(), CarError::Truncated);
    assert_eq!(CarReader::new(&[0]).unwrap_err(), CarError::HeaderFields);
    assert_eq!(CarReader::new(&car[..10]).unwrap_err(), CarError::Truncated);

    // Cut anywhere inside the block: the header reads, the block fails.
    for cut in car.len() - 37..car.len() {
        let mut r = CarReader::new(&car[..cut]).unwrap();
        assert_eq!(
            r.next().unwrap().unwrap_err(),
            CarError::Truncated,
            "cut at {cut}"
        );
        assert!(r.next().is_none(), "the reader must stop after an error");
    }
    // A block shorter than a CID.
    let mut short = Vec::new();
    write_header(&mut short, &root);
    short.extend_from_slice(&[3, 1, 2, 3]);
    assert_eq!(
        CarReader::new(&short).unwrap().next().unwrap().unwrap_err(),
        CarError::BlockTooShort
    );
    // A block named by a version 0 CID.
    let mut v0 = Vec::new();
    write_header(&mut v0, &root);
    v0.push(36);
    v0.extend_from_slice(&[0x12, 0x20]);
    v0.extend_from_slice(&[0u8; 34]);
    assert!(matches!(
        CarReader::new(&v0).unwrap().next().unwrap(),
        Err(CarError::Cid(_))
    ));

    // Headers: version 2, no roots, roots that are not CIDs, not a map.
    let header = |write: &dyn Fn(&mut Encoder<'_>)| {
        let mut h = Vec::new();
        write(&mut Encoder::new(&mut h));
        let mut out = vec![h.len() as u8];
        out.extend_from_slice(&h);
        out
    };
    let cases: [&dyn Fn(&mut Encoder<'_>); 5] = [
        &|e| {
            e.map(2)
                .text("roots")
                .array(1)
                .cid(&root)
                .text("version")
                .int(2);
        },
        &|e| {
            e.map(1).text("version").int(1);
        },
        &|e| {
            e.map(1).text("roots").array(0);
        },
        &|e| {
            e.map(2)
                .text("roots")
                .array(1)
                .text("bafy")
                .text("version")
                .int(1);
        },
        &|e| {
            e.array(0);
        },
    ];
    for (i, case) in cases.iter().enumerate() {
        assert!(CarReader::new(&header(case)).is_err(), "header case {i}");
    }
    // An empty list of roots and extra metadata are both allowed.
    let ok = header(&|e| {
        e.map(3)
            .text("note")
            .text("hi")
            .text("roots")
            .array(0)
            .text("version")
            .int(1);
    });
    assert_eq!(CarReader::new(&ok).unwrap().roots(), &[]);
}

#[test]
fn random_car_bytes_never_panic() {
    let root = Cid::of_drisl(b"x");
    let mut car = Vec::new();
    write_header(&mut car, &root);
    for i in 0..5u8 {
        write_block(&mut car, &Cid::of_drisl(&[i]), &[i; 20]);
    }
    let mut rng = Rng::new(99);
    for _ in 0..50_000 {
        let mut bytes = car.clone();
        for _ in 0..1 + rng.index(3) {
            let at = rng.index(bytes.len());
            match rng.below(3) {
                0 => bytes[at] = rng.next_u64() as u8,
                1 => bytes.truncate(at),
                _ => bytes.insert(at, rng.next_u64() as u8),
            }
            if bytes.is_empty() {
                break;
            }
        }
        if let Ok(reader) = CarReader::new(&bytes) {
            for block in reader {
                if block.is_err() {
                    break;
                }
            }
        }
    }
}

#[test]
fn errors_say_something() {
    use solarpds_repo::{BadSignature, KeyError, WriteError};
    let drisl = solarpds_drisl::validate(&[0xff]).unwrap_err();
    let cid =
        solarpds_drisl::Cid::parse("QmbWqxBEKC3P8tqsKc98xmWNzrzDtRLMiMPL8wBuTGsMnR").unwrap_err();
    let messages = [
        CommitError::Encoding(drisl).to_string(),
        CommitError::Fields.to_string(),
        CommitError::Version.to_string(),
        CommitError::Did.to_string(),
        CommitError::Rev.to_string(),
        CommitError::LinkCodec.to_string(),
        CarError::Truncated.to_string(),
        CarError::Header(drisl).to_string(),
        CarError::HeaderFields.to_string(),
        CarError::BlockTooShort.to_string(),
        CarError::Cid(cid).to_string(),
        KeyError::Encoding.to_string(),
        KeyError::UnsupportedCurve.to_string(),
        KeyError::InvalidKey.to_string(),
        BadSignature.to_string(),
        WriteError::<std::convert::Infallible>::TooManyOps.to_string(),
        WriteError::<std::convert::Infallible>::InvalidPath(3).to_string(),
        WriteError::<std::convert::Infallible>::DuplicatePath(3).to_string(),
        WriteError::<std::convert::Infallible>::AlreadyExists(3).to_string(),
        WriteError::<std::convert::Infallible>::NotFound(3).to_string(),
        WriteError::<std::convert::Infallible>::NotInvertible.to_string(),
        WriteError::<std::convert::Infallible>::Tree(solarpds_mst::Error::Failed).to_string(),
    ];
    for (i, m) in messages.iter().enumerate() {
        assert!(m.len() > 10, "message {i} is too short to help: {m:?}");
        assert_eq!(
            messages.iter().filter(|other| *other == m).count(),
            1,
            "message {i} is not unique: {m:?}"
        );
    }
    // Errors about one write in a batch say which.
    assert!(messages[16].contains('3'));
    // A wrapped error keeps the inner message.
    assert!(messages[0].contains(&drisl.to_string()));
}

mod stream {
    use super::*;
    use solarpds_repo::{CarItem, CarStream, CarStreamError};

    type Blocks = Vec<(Cid, Vec<u8>)>;

    fn sample_car(rng: &mut Rng, blocks: usize) -> (Vec<u8>, Cid, Blocks) {
        let blocks: Vec<(Cid, Vec<u8>)> = (0..blocks)
            .map(|i| {
                let len = if i % 7 == 3 { 0 } else { rng.index(600) };
                let data = rng.bytes(len);
                (Cid::of_drisl(&data), data)
            })
            .collect();
        let root = blocks[0].0;
        let mut car = Vec::new();
        write_header(&mut car, &root);
        for (cid, data) in &blocks {
            write_block(&mut car, cid, data);
        }
        (car, root, blocks)
    }

    /// Feeds `car` to a stream in the given pieces and collects what comes out.
    fn read_in_pieces(
        car: &[u8],
        mut next_len: impl FnMut() -> usize,
    ) -> Result<(Vec<Cid>, Blocks), CarError> {
        let mut stream = CarStream::new(1 << 20);
        let (mut roots, mut blocks) = (Vec::new(), Vec::new());
        let mut rest = car;
        while !rest.is_empty() {
            let (piece, tail) = rest.split_at(next_len().clamp(1, rest.len()));
            rest = tail;
            stream
                .push(piece, |item| -> Result<(), ()> {
                    match item {
                        CarItem::Header { roots: r } => roots = r.to_vec(),
                        CarItem::Block { cid, data } => blocks.push((cid, data.to_vec())),
                    }
                    Ok(())
                })
                .map_err(|e| match e {
                    CarStreamError::Car(e) => e,
                    CarStreamError::Handler(()) => panic!("this handler never refuses"),
                })?;
        }
        stream.finish()?;
        Ok((roots, blocks))
    }

    #[test]
    fn however_the_input_is_cut_the_same_blocks_come_out() {
        let mut rng = Rng::new(21);
        let (car, root, blocks) = sample_car(&mut rng, 60);
        // All at once, a byte at a time, and in random pieces.
        assert_eq!(
            read_in_pieces(&car, || usize::MAX).unwrap(),
            (vec![root], blocks.clone())
        );
        assert_eq!(
            read_in_pieces(&car, || 1).unwrap(),
            (vec![root], blocks.clone())
        );
        for _ in 0..200 {
            let max = 1 + rng.index(900);
            let got = read_in_pieces(&car, || 1 + rng.index(max)).unwrap();
            assert_eq!(got, (vec![root], blocks.clone()));
        }
        // It agrees with the reader that takes the whole file.
        let whole: Vec<(Cid, Vec<u8>)> = CarReader::new(&car)
            .unwrap()
            .map(|b| b.map(|(c, d)| (c, d.to_vec())).unwrap())
            .collect();
        assert_eq!(whole, blocks);
    }

    #[test]
    fn input_that_stops_early_is_noticed() {
        let mut rng = Rng::new(22);
        let (car, _, blocks) = sample_car(&mut rng, 6);
        // Cut at every length short of the whole file. Either the reader
        // fails, or the cut fell exactly between two blocks and it returns
        // fewer blocks, which is a valid shorter file. It never invents one.
        for cut in 0..car.len() {
            match read_in_pieces(&car[..cut], || 1 + rng.index(50)) {
                Err(e) => assert_eq!(e, CarError::Truncated, "cut at {cut}"),
                Ok((_, got)) => {
                    assert!(got.len() < blocks.len(), "cut at {cut}");
                    assert_eq!(got, blocks[..got.len()], "cut at {cut}");
                }
            }
        }
        // Nothing at all is not a CAR file.
        assert_eq!(CarStream::new(100).finish(), Err(CarError::Truncated));
    }

    #[test]
    fn an_oversized_section_is_refused_before_it_is_buffered() {
        let root = Cid::of_drisl(b"x");
        let mut car = Vec::new();
        write_header(&mut car, &root);
        // The length prefix of a 100 MB block, and none of the block.
        solarpds_drisl::varint::write(100_000_000, &mut car);
        let mut stream = CarStream::new(1 << 20);
        let err = stream
            .push(&car, |_| -> Result<(), ()> { Ok(()) })
            .unwrap_err();
        assert_eq!(err, CarStreamError::Car(CarError::TooLarge));
        // Having failed, it takes no more.
        assert_eq!(
            stream
                .push(b"more", |_| -> Result<(), ()> { Ok(()) })
                .unwrap_err(),
            CarStreamError::Car(CarError::Failed)
        );
        assert_eq!(stream.finish(), Err(CarError::Failed));

        // A section exactly at the limit is fine; one byte over is not.
        let data = vec![7u8; 1000];
        let cid = Cid::of_drisl(&data);
        let mut car = Vec::new();
        write_header(&mut car, &cid);
        write_block(&mut car, &cid, &data);
        let limit = Cid::LEN + data.len();
        assert!(
            CarStream::new(limit)
                .push(&car, |_| -> Result<(), ()> { Ok(()) })
                .is_ok()
        );
        assert_eq!(
            CarStream::new(limit - 1)
                .push(&car, |_| -> Result<(), ()> { Ok(()) })
                .unwrap_err(),
            CarStreamError::Car(CarError::TooLarge)
        );
        // A length prefix that can never be valid is refused once enough of
        // it has arrived to tell.
        let mut stream = CarStream::new(1 << 20);
        assert!(
            stream
                .push(&[0xff; 4], |_| -> Result<(), ()> { Ok(()) })
                .is_ok()
        );
        assert_eq!(
            stream
                .push(&[0xff; 8], |_| -> Result<(), ()> { Ok(()) })
                .unwrap_err(),
            CarStreamError::Car(CarError::Truncated)
        );
    }

    #[test]
    fn the_handler_can_refuse_and_bad_sections_are_reported() {
        let mut rng = Rng::new(23);
        let (car, _, _) = sample_car(&mut rng, 10);
        let mut stream = CarStream::new(1 << 20);
        let mut seen = 0;
        let err = stream
            .push(&car, |item| {
                seen += 1;
                if matches!(item, CarItem::Block { .. }) && seen == 4 {
                    Err("stop")
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        assert_eq!(err, CarStreamError::Handler("stop"));
        assert_eq!(seen, 4);
        assert_eq!(stream.finish(), Err(CarError::Failed));

        // A header that is not a header, and a block too short to hold a CID.
        let mut stream = CarStream::new(1 << 20);
        let err = stream
            .push(&[1, 0x80], |_| -> Result<(), ()> { Ok(()) })
            .unwrap_err();
        assert!(
            matches!(err, CarStreamError::Car(CarError::Header(_))),
            "{err:?}"
        );
        let root = Cid::of_drisl(b"x");
        let mut short = Vec::new();
        write_header(&mut short, &root);
        short.extend_from_slice(&[2, 0xaa, 0xbb]);
        assert_eq!(
            CarStream::new(100)
                .push(&short, |_| -> Result<(), ()> { Ok(()) })
                .unwrap_err(),
            CarStreamError::Car(CarError::BlockTooShort)
        );
    }

    #[test]
    fn random_stream_bytes_never_panic() {
        let mut rng = Rng::new(24);
        let (car, _, _) = sample_car(&mut rng, 5);
        for _ in 0..30_000 {
            let mut bytes = car.clone();
            for _ in 0..1 + rng.index(3) {
                if bytes.is_empty() {
                    break;
                }
                let at = rng.index(bytes.len());
                match rng.below(3) {
                    0 => bytes[at] = rng.next_u64() as u8,
                    1 => bytes.truncate(at),
                    _ => bytes.insert(at, rng.next_u64() as u8),
                }
            }
            // Whatever the stream reader makes of it, the whole-file reader
            // must make the same.
            let streamed = read_in_pieces(&bytes, || 1 + rng.index(64));
            let whole: Result<Vec<(Cid, Vec<u8>)>, CarError> = CarReader::new(&bytes)
                .and_then(|r| r.map(|b| b.map(|(c, d)| (c, d.to_vec()))).collect());
            match (streamed, whole) {
                (Ok((_, a)), Ok(b)) => assert_eq!(a, b),
                (Err(_), Err(_)) => {}
                (a, b) => panic!(
                    "the two readers disagree: {:?} against {:?}",
                    a.map(|x| x.1.len()),
                    b.map(|x| x.len())
                ),
            }
        }
    }
}

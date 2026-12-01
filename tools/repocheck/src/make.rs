//! Writes a made-up repo as a CAR file, the same every time for the same
//! size, so the checks and measurements can run without a network.
//!
//! The result goes through the same strict checks as an export from any
//! other server, which makes it a test of what the core writes as well as of
//! what it reads.

use crate::Rng;
use solarpds_drisl::{Cid, Encoder, from_json};
use solarpds_mst::{MemoryStore, Tree};
use solarpds_repo::{Commit, Curve, SigningKey, write_block, write_header};
use solarpds_syntax::Tid;

/// A record shaped like a small post.
fn record(rng: &mut Rng, collection: &str, n: usize) -> Vec<u8> {
    let mut out = Vec::new();
    // The number makes every record different, as real ones are.
    let mut text = format!("record {n} ");
    for i in 0..10 + rng.below(180) {
        text.push(char::from(b'a' + ((n + i) % 26) as u8));
    }
    // Keys in canonical order: shorter first, then byte by byte.
    Encoder::new(&mut out)
        .map(3)
        .text("text")
        .text(&text)
        .text("$type")
        .text(collection)
        .text("createdAt")
        .text("2026-01-01T00:00:00.000Z");
    out
}

/// A post that shows an image, and the image: a few kilobytes made up from
/// `n`, so each is different. The reference is the form apps write today.
fn image_post(n: usize) -> Result<(Vec<u8>, Vec<u8>), String> {
    let image: Vec<u8> = (0..1000 + (n * 37) % 3000)
        .map(|i| (i.wrapping_mul(31) ^ n) as u8)
        .collect();
    let json = format!(
        r#"{{"$type":"app.bsky.feed.post","text":"image {n}","createdAt":"2026-01-01T00:00:00.000Z",
            "embed":{{"$type":"app.bsky.embed.images","images":[{{"alt":"",
            "image":{{"$type":"blob","ref":{{"$link":"{}"}},"mimeType":"image/jpeg","size":{}}}}}]}}}}"#,
        Cid::of_raw(&image),
        image.len()
    );
    Ok((encode_json(&json)?, image))
}

fn encode_json(json: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    if !from_json(json.as_bytes())
        .map_err(|e| e.to_string())?
        .encode(&mut out)
    {
        return Err("a link that is not a CID".into());
    }
    Ok(out)
}

/// Writes a blob to `dir`, named by its CID.
fn write_blob(dir: &str, bytes: &[u8]) -> Result<(), String> {
    let path = format!("{dir}/{}", Cid::of_raw(bytes));
    std::fs::write(&path, bytes).map_err(|e| format!("{path}: {e}"))
}

/// Writes the repo to `path`. With `blobs`, one post in twenty shows an
/// image, the profile has an avatar given the old way, and the images are
/// written to that directory. Without, the repo is the same as it has always
/// been for the same size, which the budgets rely on.
pub fn run(records: usize, path: &str, blobs: Option<&str>) -> Result<(), String> {
    const COLLECTIONS: &[(&str, usize)] = &[
        ("app.bsky.feed.like", 50),
        ("app.bsky.feed.post", 25),
        ("app.bsky.feed.repost", 12),
        ("app.bsky.graph.follow", 12),
    ];
    let mut rng = Rng(records as u64);
    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    let mut blocks: Vec<(Cid, Vec<u8>)> = Vec::with_capacity(records);
    let mut clock = 1_700_000_000_000_000u64;
    for n in 0..records {
        let mut pick = rng.below(99);
        let collection = COLLECTIONS
            .iter()
            .find(|(_, weight)| {
                if pick < *weight {
                    true
                } else {
                    pick -= weight;
                    false
                }
            })
            .map_or("app.bsky.feed.like", |(name, _)| name);
        clock += 1 + rng.below(90_000_000) as u64;
        let rkey = Tid::from_parts(clock, 0).ok_or("timestamp out of range")?;
        let bytes = match blobs {
            Some(dir) if collection == "app.bsky.feed.post" && n % 20 == 0 => {
                let (post, image) = image_post(n)?;
                write_blob(dir, &image)?;
                post
            }
            _ => record(&mut rng, collection, n),
        };
        let cid = Cid::of_drisl(&bytes);
        tree.insert(&mut store, format!("{collection}/{rkey}").as_bytes(), cid)
            .map_err(|e| e.to_string())?;
        blocks.push((cid, bytes));
    }
    // And a video, larger than the server sends without a place for long
    // answers, so that the comparison with the reference streams one.
    if let Some(dir) = blobs {
        let video: Vec<u8> = (0..3_000_000u32).map(|i| (i % 253) as u8).collect();
        write_blob(dir, &video)?;
        let json = format!(
            r#"{{"$type":"app.bsky.feed.post","text":"a video","createdAt":"2026-01-01T00:00:00.000Z",
                "embed":{{"$type":"app.bsky.embed.video",
                "video":{{"$type":"blob","ref":{{"$link":"{}"}},"mimeType":"video/mp4","size":{}}}}}}}"#,
            Cid::of_raw(&video),
            video.len()
        );
        let post = encode_json(&json)?;
        let cid = Cid::of_drisl(&post);
        tree.insert(&mut store, b"app.bsky.feed.post/video", cid)
            .map_err(|e| e.to_string())?;
        blocks.push((cid, post));
    }
    let profile = match blobs {
        Some(dir) => {
            let avatar = b"an avatar, referred to the old way".to_vec();
            write_blob(dir, &avatar)?;
            encode_json(&format!(
                r#"{{"$type":"app.bsky.actor.profile","displayName":"Synthetic",
                    "avatar":{{"cid":"{}","mimeType":"image/png"}}}}"#,
                Cid::of_raw(&avatar)
            ))?
        }
        None => record(&mut rng, "app.bsky.actor.profile", 0),
    };
    let profile_cid = Cid::of_drisl(&profile);
    tree.insert(&mut store, b"app.bsky.actor.profile/self", profile_cid)
        .map_err(|e| e.to_string())?;
    blocks.push((profile_cid, profile));
    let diff = tree.flush().ok_or("the tree failed")?;

    let key = SigningKey::from_bytes(Curve::K256, &[0x42; 32]).map_err(|e| e.to_string())?;
    let rev = Tid::from_parts(clock + 1, 0).ok_or("timestamp out of range")?;
    let commit = Commit::sign(
        "did:plc:synthetic2222222222222222",
        rev,
        diff.root,
        None,
        &key,
    );
    let mut commit_bytes = Vec::new();
    commit.encode(&mut commit_bytes);
    let commit_cid = Cid::of_drisl(&commit_bytes);

    let mut car = Vec::new();
    write_header(&mut car, &commit_cid);
    write_block(&mut car, &commit_cid, &commit_bytes);
    for (cid, bytes) in diff.added.iter().chain(blocks.iter()) {
        write_block(&mut car, cid, bytes);
    }
    std::fs::write(path, &car).map_err(|e| format!("{path}: {e}"))?;
    println!("wrote {path}: {} records, {} bytes", records + 1, car.len());
    println!("key {}", key.public().to_multikey());
    Ok(())
}

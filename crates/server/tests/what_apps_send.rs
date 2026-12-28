//! What apps send that is not quite as it should be, and what comes of it: a like
//! that is made twice, a picture that is sent as something else, a profile whose
//! picture is named as in the network's first months, a record that says of its
//! picture what it is not, and a body that is too large. As the reference answers
//! each of them, but where a test says otherwise.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, Reply, Server, connect, now, read_reply, request, start};
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_store::RecordWrite;
use std::io::Write;

const LIKE: &str = "app.bsky.feed.like";
const PROFILE: &str = "app.bsky.actor.profile";
const CREATE: &str = "com.atproto.repo.createRecord";
const PUT: &str = "com.atproto.repo.putRecord";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0";

/// An app that is signed in with an app password.
struct App<'s> {
    server: &'s Server,
    bearer: String,
}

impl App<'_> {
    fn new(server: &Server) -> App<'_> {
        let who = json!({"identifier": HANDLE, "password": server.app_password});
        let target = "/xrpc/com.atproto.server.createSession";
        let json = "Content-Type: application/json\r\n";
        let session = request(server, "POST", target, json, &who.to_string()).json();
        let bearer = format!(
            "Authorization: Bearer {}\r\n",
            session["accessJwt"].as_str().unwrap()
        );
        App { server, bearer }
    }

    fn post(&self, nsid: &str, input: &Value) -> Reply {
        let headers = format!("{}Content-Type: application/json\r\n", self.bearer);
        let target = format!("/xrpc/{nsid}");
        request(self.server, "POST", &target, &headers, &input.to_string())
    }

    /// Makes a record, and gives its key.
    #[track_caller]
    fn make(&self, record: &Value, more: Value) -> String {
        let mut input = json!({"repo": DID, "collection": record["$type"], "record": record});
        for (name, value) in more.as_object().unwrap() {
            input[name] = value.clone();
        }
        let reply = self.post(CREATE, &input);
        assert_eq!(reply.status, 200, "{}", reply.text());
        key_of(&reply.json()["uri"])
    }

    /// Saves a profile.
    fn save(&self, profile: &Value, more: Value) -> Reply {
        let mut input =
            json!({"repo": DID, "collection": PROFILE, "rkey": "self", "record": profile});
        for (name, value) in more.as_object().unwrap() {
            input[name] = value.clone();
        }
        self.post(PUT, &input)
    }

    /// The profile that is kept.
    fn profile(&self) -> Value {
        let target =
            format!("/xrpc/com.atproto.repo.getRecord?repo={DID}&collection={PROFILE}&rkey=self");
        request(self.server, "GET", &target, "", "").json()["value"].clone()
    }

    /// The keys of a collection's records, newest first.
    fn keys(&self, collection: &str) -> Vec<String> {
        let target =
            format!("/xrpc/com.atproto.repo.listRecords?repo={DID}&collection={collection}");
        let reply = request(self.server, "GET", &target, "", "").json();
        let records = reply["records"].as_array().unwrap();
        records
            .iter()
            .map(|record| key_of(&record["uri"]))
            .collect()
    }

    /// Sends a file, with these lines of a head to say what it is, and gives the
    /// blob in the answer.
    #[track_caller]
    fn upload(&self, says: &str, file: &[u8]) -> Value {
        let mut stream = connect(self.server);
        write!(
            stream,
            "POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: a\r\n{}{says}Content-Length: {}\r\n\r\n",
            self.bearer,
            file.len()
        )
        .unwrap();
        stream.write_all(file).unwrap();
        let reply = read_reply(&mut stream, false);
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()["blob"].clone()
    }
}

fn key_of(uri: &Value) -> String {
    let uri = uri.as_str().unwrap();
    uri.rsplit('/').next().unwrap().to_owned()
}

/// A like, a repost, a follow or a block.
fn of(collection: &str, subject: Value) -> Value {
    json!({"$type": collection, "subject": subject, "createdAt": "2026-12-22T00:00:00.000Z"})
}

fn like(post: &str) -> Value {
    let uri = format!("at://did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/app.bsky.feed.post/{post}");
    of(
        LIKE,
        json!({"uri": uri, "cid": Cid::of_raw(b"a post").to_string()}),
    )
}

/// Puts a record there as no app may any more: straight into the store, as it is
/// when an account has brought it along.
fn bring(server: &Server, collection: &str, rkey: &str, record: &Value) {
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(record.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    let write = RecordWrite::Create {
        collection,
        rkey,
        record: &bytes,
    };
    let time = now() * 1_000_000;
    server.store().write(DID, &[write], time).unwrap();
}

#[test]
fn of_a_like_made_twice_one_is_left() {
    let server = start("sent-twice");
    let app = App::new(&server);
    let follow = |collection: &str| of(collection, json!("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"));
    let mut repost = like("one");
    repost["$type"] = json!("app.bsky.feed.repost");
    for record in [
        like("one"),
        repost,
        follow("app.bsky.graph.follow"),
        follow("app.bsky.graph.block"),
    ] {
        let collection = record["$type"].as_str().unwrap();
        let first = app.make(&record, json!({}));
        // The answer is that of any new record: it has a place of its own. That it is to
        // be checked in any case changes nothing.
        let second = app.make(&record, json!({"validate": true}));
        assert_ne!(first, second);
        let left = app.keys(collection);
        assert_eq!(left, std::slice::from_ref(&second), "{collection}");
        // So taking it back takes it back.
        let gone = json!({"repo": DID, "collection": collection, "rkey": second});
        let reply = app.post("com.atproto.repo.deleteRecord", &gone);
        assert_eq!(reply.status, 200, "{}", reply.text());
        assert!(app.keys(collection).is_empty(), "{collection}");
    }

    // Of another post it is another like. One that is asked for unchecked is made
    // beside the first, and so is one of a batch or one put at a place: only an app
    // that makes one record is likely to not know of the other.
    let one = app.make(&like("one"), json!({}));
    let two = app.make(&like("two"), json!({}));
    let unchecked = app.make(&like("one"), json!({"validate": false}));
    assert_eq!(app.keys(LIKE), [unchecked, two.clone(), one]);
    let write = json!({"$type": "com.atproto.repo.applyWrites#create", "collection": LIKE, "value": like("one")});
    let reply = app.post(
        "com.atproto.repo.applyWrites",
        &json!({"repo": DID, "writes": [write]}),
    );
    assert_eq!(reply.status, 200, "{}", reply.text());
    let put =
        json!({"repo": DID, "collection": LIKE, "rkey": "3zzzzzzzzzzzz", "record": like("one")});
    assert_eq!(app.post(PUT, &put).status, 200);
    assert_eq!(app.keys(LIKE).len(), 5);

    // With a commit expected that is not the last any more, all stays as it is.
    let stale = json!({
        "repo": DID,
        "collection": LIKE,
        "record": like("one"),
        "swapCommit": Cid::of_raw(b"a commit").to_string(),
    });
    let refused = app.post(CREATE, &stale);
    assert_eq!(refused.error(), (400, "InvalidSwap".into()));
    assert_eq!(app.keys(LIKE).len(), 5);
    // And all of them give way to the next.
    let last = app.make(&like("one"), json!({}));
    assert_eq!(app.keys(LIKE), [last, two]);
}

/// The person let it make likes, and not take any out. Nothing is lost by this one: the
/// post is liked before and after.
#[test]
fn an_app_that_may_only_make_likes_replaces_one_too() {
    let server = start("sent-twice-by-an-app");
    let app = Client::public(1);
    let access = app
        .sign_in(&server, "atproto repo:app.bsky.feed.like?action=create")
        .access;
    let input = json!({"repo": DID, "collection": LIKE, "record": like("one")});
    let made: Vec<Reply> = (0..2)
        .map(|_| app.procedure(&server, &access, CREATE, &input))
        .collect();
    for reply in &made {
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    // Counted as the one new record that was asked for.
    let left = |reply: &Reply| -> u32 {
        let left = reply.header("ratelimit-remaining").unwrap();
        left.parse().unwrap()
    };
    assert_eq!(left(&made[0]) - left(&made[1]), 3);
    assert_eq!(
        App::new(&server).keys(LIKE),
        [key_of(&made[1].json()["uri"])]
    );
}

/// How a file begins, by hand: enough of each to know it by.
fn file(kind: &str) -> Vec<u8> {
    let branded = |brand: &[u8; 4]| [b"\0\0\0\x18ftyp", &brand[..], b"\0\0\0\0mif1isom"].concat();
    let ebml = |name: &[u8]| {
        let length = 0x80 | u8::try_from(name.len()).unwrap();
        let fields: &[u8] = b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01\x42\xf7\x81\x01\x42\xf2\x81\x04\x42\xf3\x81\x08\x42\x82";
        [fields, &[length], name, b"\x42\x87\x81\x04\x42\x85\x81\x02"].concat()
    };
    match kind {
        "jpeg" => b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01".to_vec(),
        "jpeg-ls" => b"\xff\xd8\xff\xf7\0\x0b\x08\0\x01".to_vec(),
        "png" => PNG.to_vec(),
        "gif" => b"GIF89a\x01\0\x01\0\0\0\0".to_vec(),
        "older gif" => b"GIF87a\x01\0\x01\0\0\0\0".to_vec(),
        "webp" => b"RIFF\x24\0\0\0WEBPVP8 ".to_vec(),
        "webm" => ebml(b"webm"),
        // Some put a checksum before all the rest, and the name right after it.
        "webm, checked" => {
            b"\x1a\x45\xdf\xa3\x91\xbf\x84\x01\x02\x03\x04\x42\x82\x84webm\x42\x86\x81\x01".to_vec()
        }
        "mkv" => ebml(b"matroska"),
        "text" => b"RIFF and GIF and ftyp are words".to_vec(),
        "short" => b"\xff\xd8".to_vec(),
        "nothing" => Vec::new(),
        brand => branded(brand.as_bytes().try_into().unwrap()),
    }
}

#[test]
fn a_file_is_what_it_begins_as() {
    let server = start("sent-as-something-else");
    let app = App::new(&server);
    let plain = "application/octet-stream";
    let form = "application/x-www-form-urlencoded";
    for (kind, says, kept) in [
        // What only looks one way is that, whatever it is called.
        ("jpeg", form, "image/jpeg"),
        ("jpeg", "", "image/jpeg"),
        ("jpeg", "image/png", "image/jpeg"),
        ("jpeg", "image/jpg", "image/jpeg"),
        ("png", plain, "image/png"),
        ("png", "image/jpeg", "image/png"),
        ("png", "text/html", "image/png"),
        ("gif", "*/*", "image/gif"),
        ("gif", "image/png; charset=utf-8", "image/gif"),
        ("older gif", plain, "image/gif"),
        ("webp", "image/jpeg", "image/webp"),
        // One that moves begins as one that does not.
        ("png", "image/apng", "image/apng"),
        ("avif", form, "image/avif"),
        ("avif", "image/heic", "image/avif"),
        ("avis", "image/jpeg", "image/avif"),
        // Of the others the header may know more, if it names one of the kin.
        ("mif1", "image/avif", "image/avif"),
        ("mif1", "image/heic", "image/heic"),
        ("mif1", "image/png", "image/heif"),
        ("mif1", "", "image/heif"),
        ("heic", plain, "image/heic"),
        ("heic", "image/heif", "image/heif"),
        ("heic", "image/avif", "image/heic"),
        ("heix", "image/jpeg", "image/heic"),
        ("isom", form, "video/mp4"),
        ("isom", "image/png", "video/mp4"),
        ("isom", "video/*", "video/mp4"),
        ("isom", "video/webm", "video/mp4"),
        ("isom", "video/quicktime", "video/mp4"),
        ("isom", "audio/mpeg", "video/mp4"),
        ("isom", "audio/mp4", "audio/mp4"),
        ("mp42", "video/x-matroska", "video/mp4"),
        ("mp42", "audio/x-m4a", "audio/x-m4a"),
        ("mp41", "audio/m4a", "audio/m4a"),
        ("avc1", plain, "video/mp4"),
        ("hvc1", plain, "video/mp4"),
        ("av01", plain, "video/mp4"),
        ("dash", plain, "video/mp4"),
        ("cmfc", plain, "video/mp4"),
        ("MSNV", plain, "video/mp4"),
        ("XAVC", plain, "video/mp4"),
        ("qt  ", plain, "video/quicktime"),
        ("qt  ", "video/mp4", "video/mp4"),
        ("qt  ", "video/x-matroska", "video/quicktime"),
        ("M4V ", plain, "video/x-m4v"),
        ("M4A ", "", "audio/x-m4a"),
        ("M4A ", "audio/mpeg", "audio/x-m4a"),
        ("3gp4", plain, "video/3gpp"),
        ("3g2a", plain, "video/3gpp2"),
        ("webm", form, "video/webm"),
        ("webm", "video/mp4", "video/webm"),
        ("webm", "audio/webm", "audio/webm"),
        ("webm, checked", plain, "video/webm"),
        // What is not known here is what its header says, and so is what is too short.
        ("mkv", "video/x-matroska", "video/x-matroska"),
        ("jpeg-ls", "image/jls", "image/jls"),
        ("crx ", "image/x-canon-cr3", "image/x-canon-cr3"),
        ("text", "text/plain", "text/plain"),
        ("text", "", plain),
        ("short", "image/jpeg", "image/jpeg"),
        ("nothing", "text/plain", "text/plain"),
    ] {
        let mut file = file(kind);
        // Each is another file, since one that is here already is not taken in again.
        if !matches!(kind, "short" | "nothing") {
            file.extend_from_slice(says.as_bytes());
        }
        let header = match says {
            "" => String::new(),
            says => format!("Content-Type: {says}\r\n"),
        };
        let blob = app.upload(&header, &file);
        assert_eq!(blob["mimeType"], kept, "{kind} as {says:?}");
        assert_eq!(blob["size"], file.len());
    }
}

/// `curl --data-binary` sends a picture as a form. A profile that shows it is good.
#[test]
fn a_picture_sent_as_a_form_can_be_shown() {
    let server = start("sent-as-a-form");
    let app = App::new(&server);
    let form = "Content-Type: application/x-www-form-urlencoded\r\n";
    let avatar = app.upload(form, PNG);
    let profile = json!({"$type": PROFILE, "avatar": avatar});
    let reply = app.save(&profile, json!({}));
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(app.profile(), profile);
}

/// A post shows what is kept as an MP4 and no other film. So one that is, and that its app
/// calls something else, has to be known for it, and a QuickTime film goes as the MP4 that
/// its app calls it.
#[test]
fn a_film_sent_as_another_kind_can_be_shown() {
    let server = start("sent-as-another-kind");
    let app = App::new(&server);
    for (kind, says) in [
        ("isom", "video/quicktime"),
        ("mp42", "video/x-matroska"),
        ("qt  ", "video/mp4"),
    ] {
        let video = app.upload(&format!("Content-Type: {says}\r\n"), &file(kind));
        let post = json!({
            "$type": "app.bsky.feed.post",
            "text": "a film",
            "createdAt": "2026-12-22T00:00:00.000Z",
            "embed": {"$type": "app.bsky.embed.video", "video": video},
        });
        app.make(&post, json!({"validate": true}));
    }
}

/// The server before this one took an app's word, and called a PNG a JPEG. The record that
/// came with it does too, and is not to be changed by anyone but its owner.
#[test]
fn a_picture_that_came_under_a_wrong_name_keeps_it() {
    let server = start("came-under-a-wrong-name");
    let app = App::new(&server);
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let time = now() * 1_000_000;
    store
        .upload_blob(&account, &mut &PNG[..], "image/jpeg", time)
        .unwrap();
    let avatar = json!({
        "$type": "blob",
        "ref": {"$link": Cid::of_raw(PNG).to_string()},
        "mimeType": "image/jpeg",
        "size": PNG.len(),
    });
    let mut profile = json!({"$type": PROFILE, "avatar": avatar});
    bring(&server, PROFILE, "self", &profile);
    // An app that sends the same picture once more is told what it is here,
    assert_eq!(app.upload("Content-Type: image/png\r\n", PNG), avatar);
    // and one that changes something else can save the rest as it was.
    profile["displayName"] = json!("Ann");
    let reply = app.save(&profile, json!({}));
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(app.profile(), profile);
}

#[test]
fn a_profile_from_the_first_months_can_be_saved_again() {
    let server = start("first-months");
    let app = App::new(&server);
    let avatar = app.upload("Content-Type: image/png\r\n", PNG);
    let banner = app.upload("Content-Type: image/jpeg\r\n", &file("jpeg"));
    let old = |blob: &Value, mime: &str| json!({"cid": blob["ref"]["$link"], "mimeType": mime});
    let mut profile = json!({
        "$type": PROFILE,
        "avatar": old(&avatar, "image/png"),
        "banner": old(&banner, "image/jpeg"),
        "displayName": "Ann",
    });
    // The first profile that an account has here cannot be from then.
    let refused = app.save(&profile, json!({}));
    assert_eq!(refused.error(), (400, "InvalidRequest".into()));
    bring(&server, PROFILE, "self", &profile);

    // Her app shows her the profile as it is, she changes her name, and it sends all
    // of it back.
    profile["displayName"] = json!("Ann of the hills");
    for (more, status) in [
        (json!({}), json!("valid")),
        (json!({"validate": false}), Value::Null),
    ] {
        // What the old form calls it counts for nothing beside what is here.
        profile["avatar"] = old(&avatar, "image/jpeg");
        profile["banner"] = old(&banner, "image/jpeg");
        let reply = app.save(&profile, more);
        assert_eq!(reply.status, 200, "{}", reply.text());
        assert_eq!(reply.json()["validationStatus"], status);
        profile["avatar"] = avatar.clone();
        profile["banner"] = banner.clone();
        assert_eq!(app.profile(), profile);
        profile["displayName"] = json!("Ann of the sea");
    }

    // Only what is exactly of that form, and only a picture that is here.
    let before = app.profile();
    let mut odd = old(&avatar, "image/png");
    odd["alt"] = json!("me");
    let gone = json!({"cid": Cid::of_raw(b"gone").to_string(), "mimeType": "image/png"});
    for (avatar, error) in [
        (odd, "InvalidRequest"),
        (
            json!({"cid": "nonsense", "mimeType": "image/png"}),
            "InvalidRequest",
        ),
        (
            json!({"cid": avatar["ref"]["$link"], "mimeType": ""}),
            "InvalidRequest",
        ),
        (gone, "BlobNotFound"),
    ] {
        let mut sent = profile.clone();
        sent["avatar"] = avatar;
        let refused = app.save(&sent, json!({}));
        assert_eq!(refused.error(), (400, error.into()), "{sent}");
    }
    assert_eq!(app.profile(), before);
}

#[test]
fn a_record_is_told_what_it_has_wrong_about_a_picture() {
    let server = start("wrong-about-a-picture");
    let app = App::new(&server);
    let right = app.upload("Content-Type: image/png\r\n", PNG);
    let mut type_is_not = right.clone();
    type_is_not["mimeType"] = json!("image/jpeg");
    let mut size_is_not = right.clone();
    size_is_not["size"] = json!(PNG.len() + 1);
    let mut is_not_here = right.clone();
    is_not_here["ref"]["$link"] = json!(Cid::of_raw(b"gone").to_string());
    for (avatar, error) in [
        (type_is_not, "InvalidMimeType"),
        (size_is_not, "InvalidSize"),
        (is_not_here, "BlobNotFound"),
    ] {
        let refused = app.save(&json!({"$type": PROFILE, "avatar": avatar}), json!({}));
        assert_eq!(refused.error(), (400, error.into()), "{}", refused.text());
    }
    let reply = app.save(&json!({"$type": PROFILE, "avatar": right}), json!({}));
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// The bound is the reference's to the byte. What is over it is refused by another status
/// here, with 400 where the reference has 413, and before it is read.
#[test]
fn a_write_is_a_million_bytes_at_most() {
    let server = start("a-million-bytes");
    let app = App::new(&server);
    let post = |size: usize| {
        let with = |text: &str| {
            json!({
                "repo": DID,
                "collection": "com.example.note",
                "record": {"$type": "com.example.note", "text": text},
            })
        };
        let empty = with("").to_string().len();
        app.post(CREATE, &with(&"a".repeat(size - empty)))
    };
    let most = post(1_000_000);
    assert_eq!(most.status, 200, "{}", most.text());
    let over = post(1_000_001);
    assert_eq!(over.error(), (400, "InvalidRequest".into()));
    assert!(over.text().contains("1000000 bytes"), "{}", over.text());
}

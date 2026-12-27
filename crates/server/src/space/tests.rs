//! The table of methods held to the lexicons, and what becomes of a request
//! for one of them over a real connection: who is let in, how its body is
//! taken, and how an answer of each kind is sent. The answers are given by
//! methods made up here, since the real ones have rules of their own. What
//! every real one does alike is in `tests/space_methods.rs`.

use super::*;
use crate::respond::{Body, with};
use crate::serve::Limits;
use serde_json::{Value, json};
use solarpds_store::PowerState;
use solarpds_testkit::run::patience;
use std::fs::File;
use std::io::Write;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::oauth_support::{
    self as support, Client, HOST, Reply, Server, connect, read_reply, request, start_with,
};

/// What the lexicons have, by name: whether it is a query, the type of the
/// body it takes, if any, and whether it is answered here.
const LEXICONS: [(&str, bool, Option<&str>, bool); 32] = {
    const JSON: Option<&str> = Some("application/json");
    const STAR: Option<&str> = Some("application/vnd.dasl.star");
    [
        ("com.atproto.managedspace.checkAccess", true, None, false),
        ("com.atproto.memberspace.listMembers", true, None, true),
        ("com.atproto.memberspace.putMembers", false, JSON, true),
        ("com.atproto.memberspace.removeMembers", false, JSON, true),
        ("com.atproto.space.applyWrites", false, JSON, true),
        ("com.atproto.space.authorizeSpaceSync", false, JSON, true),
        ("com.atproto.space.clearRecords", false, JSON, true),
        ("com.atproto.space.confirmRegistration", false, JSON, false),
        ("com.atproto.space.createRecord", false, JSON, true),
        ("com.atproto.space.createSpace", false, JSON, true),
        ("com.atproto.space.deleteRecord", false, JSON, true),
        ("com.atproto.space.deleteSpace", false, JSON, true),
        ("com.atproto.space.exportSpaceMeta", true, None, true),
        ("com.atproto.space.getBlob", true, None, true),
        ("com.atproto.space.getDelegationToken", true, None, true),
        ("com.atproto.space.getLatestCommit", true, None, true),
        ("com.atproto.space.getRecord", true, None, true),
        ("com.atproto.space.getRepo", true, None, true),
        ("com.atproto.space.getSpace", true, None, true),
        ("com.atproto.space.importRepo", false, STAR, true),
        ("com.atproto.space.importSpaceMeta", false, STAR, true),
        ("com.atproto.space.listBlobs", true, None, true),
        ("com.atproto.space.listRecords", true, None, true),
        ("com.atproto.space.listRepoOps", true, None, true),
        ("com.atproto.space.listSpaces", true, None, true),
        ("com.atproto.space.listWriters", true, None, true),
        (
            "com.atproto.space.notifyCredentialsRevoked",
            false,
            JSON,
            true,
        ),
        ("com.atproto.space.notifyRepoUpdate", false, JSON, true),
        ("com.atproto.space.notifySpaceUpdate", false, JSON, false),
        ("com.atproto.space.putRecord", false, JSON, true),
        ("com.atproto.space.removeWriter", false, JSON, true),
        ("com.atproto.space.updateSpace", false, JSON, true),
    ]
};

#[test]
fn the_table_has_what_the_lexicons_have_each_asked_the_way_they_say() {
    let mut here: Vec<_> = METHODS
        .iter()
        .map(|(name, method)| (*name, method.reads, method.takes.content_type()))
        .collect();
    here.sort_unstable();
    let theirs: Vec<_> = LEXICONS
        .iter()
        .filter(|(.., answered)| *answered)
        .map(|(name, reads, takes, _)| (*name, *reads, *takes))
        .collect();
    assert_eq!(here, theirs);
    // Every one of them is known for one, answered or not.
    assert!(LEXICONS.iter().all(|(name, ..)| is_ours(name)));
}

#[test]
fn a_name_is_known_for_one_of_these_by_how_it_begins() {
    for ours in [
        "com.atproto.space.getNothing",
        "COM.atproto.Space.getRecord",
        "com.atproto.personalspace.anything",
        "com.atproto.managedspace.",
    ] {
        assert!(is_ours(ours), "{ours}");
    }
    for other in [
        "com.atproto.space",
        "com.atproto.spaces.getRecord",
        "com.atproto.repo.getRecord",
        "org.example.com.atproto.space.getRecord",
        "com.atproto.spac\u{e9}.x",
        "",
    ] {
        assert!(!is_ours(other), "{other}");
    }
}

/// The methods made up.
pub(super) static MADE_UP: [(&str, Method); 8] = [
    (
        "com.atproto.space.testFile",
        Method::query(Who::Anyone, file),
    ),
    (
        "com.atproto.space.testCall",
        Method::query(Who::Anyone, told),
    ),
    (
        "com.atproto.space.testReader",
        Method::query(Who::Reader, told),
    ),
    (
        "com.atproto.space.testCredential",
        Method::query(Who::Credential, told),
    ),
    (
        "com.atproto.space.testService",
        Method::write(Who::Service, Takes::Json(1000), told),
    ),
    (
        "com.atproto.space.testStranger",
        Method::write(Who::Anyone, Takes::Json(1000), told),
    ),
    (
        "com.atproto.space.testAccount",
        Method::write(Who::Account, Takes::Json(1000), told),
    ),
    (
        "com.atproto.space.testTake",
        Method::write(Who::Anyone, Takes::File(MOST), take),
    ),
];

/// The most `testTake` takes, in bytes.
const MOST: u64 = 100_000;

/// The archives `testFile` was asked for by name and began to make.
static MADE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether it began to make the one of this name.
fn made(name: &str) -> bool {
    hold(&MADE).iter().any(|made| made == name)
}

/// Byte `at` of every file made here.
fn byte(at: usize) -> u8 {
    (at % 251) as u8
}

/// Answers with a file of `size` bytes and 100 more, which are not to be sent.
/// It stands at its end, and is sent from its beginning all the same. With `long` it says first that this will be a long one, and with
/// `slowly` it takes that many milliseconds over it.
fn file(office: Office<'_>, call: &Call, _: &Caller, _: Given<'_>) -> Result<Response, Failure> {
    let params = call.params();
    let number = |name: &str| params.integer(name, 0, u64::MAX, 0);
    let (size, slowly) = (number("size")?, number("slowly")?);
    if params.optional("long")?.is_some() {
        office.long(&office.app())?;
        // As it may be of a handler that is not sure it did.
        office.long(&office.app())?;
    }
    if let Some(name) = params.optional("name")? {
        hold(&MADE).push(name.into());
    }
    std::thread::sleep(Duration::from_millis(slowly));
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "solarpds-space-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::SeqCst)
    );
    let path = std::env::temp_dir().join(name);
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let bytes: Vec<u8> = (0..size as usize).map(byte).collect();
    file.write_all(&bytes).unwrap();
    file.write_all(&[0xff; 100]).unwrap();
    let mut response = with(200, "application/vnd.dasl.star", Vec::new());
    response.body = Body::File(Arc::new(file), size);
    Ok(response)
}

/// Says what it was asked and by whom, or answers as it is told to.
fn told(
    _: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    match params.optional("answer")?.as_deref() {
        Some("later") => {
            return Err(Failure::new(503, "ServiceUnavailable", "not now").after(17));
        }
        Some("often") => return Err(Failure::new(429, "RateLimitExceeded", "too often")),
        _ => {}
    }
    let headers = &call.headers;
    let said = json!({
        "name": call.name,
        "query": call.query,
        "caller": match caller {
            Caller::Stranger => "stranger",
            Caller::Account(auth) => &auth.account.did,
        },
        "authorization": match &call.credentials {
            Credentials::Header(header) => Some(header),
            _ => None,
        },
        "audience": headers.audience,
        "input": headers.signature_input,
        "signature": headers.signature,
        "accept": headers.accept_signature,
        "from": call.from.map(|from| from.to_string()),
        "given": match given {
            Given::Json(bytes) => Some(bytes.len()),
            _ => None,
        },
    });
    Ok(with(200, "application/json", said.to_string().into_bytes()))
}

/// Reads `part` bytes of its body, or all of it, and says how much there
/// was. With `refuse` it does not begin.
fn take(_: Office<'_>, call: &Call, _: &Caller, given: Given<'_>) -> Result<Response, Failure> {
    let params = call.params();
    if params.optional("refuse")?.is_some() {
        return Err(invalid("not this one"));
    }
    let Given::Body(body) = given else {
        return Err(internal("no body was given"));
    };
    let part = params.integer("part", 1, u64::MAX, u64::MAX)?;
    let mut bytes = Vec::new();
    let read = body.take(part).read_to_end(&mut bytes);
    // Whatever is said of a body that did not all come is not sent.
    let said = match read {
        Ok(n) => json!({"bytes": n, "sum": sum(&bytes)}),
        Err(e) => json!({"failed": e.to_string()}),
    };
    Ok(with(200, "application/json", said.to_string().into_bytes()))
}

/// The sum of some bytes.
fn sum(bytes: &[u8]) -> u64 {
    bytes.iter().map(|b| u64::from(*b)).sum()
}

/// A server for the test of this name, within these limits.
fn server(name: &str, limits: Limits) -> Server {
    start_with(&format!("space-{name}"), limits, &[])
}

/// The path of a method made up here, `what` being the end of its name and
/// its parameters.
fn made_up(what: &str) -> String {
    format!("/xrpc/com.atproto.space.test{what}")
}

/// Asks with `GET`.
fn get(server: &Server, what: &str, headers: &str) -> Reply {
    request(server, "GET", &made_up(what), headers, "")
}

/// Asks with `POST` and JSON.
fn post(server: &Server, what: &str, headers: &str, body: &str) -> Reply {
    let headers = format!("Content-Type: application/json\r\n{headers}");
    request(server, "POST", &made_up(what), &headers, body)
}

/// Asks for something and does not read the answer.
fn unread(server: &Server, what: &str) -> TcpStream {
    let mut stream = connect(server);
    let path = made_up(what);
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {HOST}\r\n\r\n").unwrap();
    stream
}

/// Waits until something is so.
fn until(what: &str, so: impl Fn() -> bool) {
    let began = Instant::now();
    while !so() {
        assert!(began.elapsed() < patience(), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Holds a reply to what every answer about a space has.
fn assert_dressed(reply: &Reply, what: &str) {
    assert_eq!(
        reply.header("cache-control"),
        Some("private, no-store"),
        "{what}"
    );
    let has = |name: &str, value: &str| {
        let all = reply.header(name).unwrap_or_default();
        all.split(',').any(|one| one.trim() == value)
    };
    assert!(has("vary", "Authorization"), "{what}");
    for name in PROOF.split(", ").chain(EXPOSED.split(", ")) {
        assert!(has("access-control-expose-headers", name), "{what}: {name}");
    }
    let asks = matches!(reply.status, 429 | 503);
    assert_eq!(reply.header("retry-after").is_some(), asks, "{what}");
}

/// A file larger than one that needs no place, in bytes.
const LONG: usize = 6 * 1024 * 1024;

#[test]
fn a_file_is_sent_whole_from_where_it_stands_and_only_its_length_for_a_head() {
    let server = server("file", Limits::default());
    for size in [0, 1, 70_000, LONG] {
        let reply = get(&server, &format!("File?size={size}"), "");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body.len(), size);
        assert!(reply.body.iter().enumerate().all(|(at, b)| *b == byte(at)));
        assert_dressed(&reply, "a file");
        let head = request(
            &server,
            "HEAD",
            &made_up(&format!("File?size={size}")),
            "",
            "",
        );
        assert_eq!(head.status, 200);
        assert_eq!(
            head.header("content-length").unwrap(),
            size.to_string().as_str()
        );
        assert_eq!(head.header("content-type"), reply.header("content-type"));
    }
    // A client of HTTP/1.0 has it too, since its length is known, and the
    // connection ends after it.
    let mut stream = connect(&server);
    let path = made_up("File?size=70000");
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {HOST}\r\n\r\n").unwrap();
    let mut all = Vec::new();
    stream.read_to_end(&mut all).unwrap();
    let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    assert_eq!(all.len() - end, 70_000);
}

#[test]
fn a_long_answer_has_its_place_before_any_of_it_is_made() {
    let one = Limits {
        max_streams: 1,
        // Nobody's place is taken from them here for reading slowly.
        stall: Duration::from_secs(600),
        ..Limits::default()
    };
    let server = server("long", one);
    let busy = "Too many repos or blobs are being sent at once; try again shortly";
    // One is being made, and has the only place there is.
    let first = unread(
        &server,
        &format!("File?size={LONG}&long=1&slowly=600&name=first"),
    );
    until("the first is not made", || made("first"));
    let second = get(&server, &format!("File?size={LONG}&long=1&name=second"), "");
    assert_eq!(second.status, 503);
    assert_eq!(second.json()["message"], busy);
    assert_dressed(&second, "a refusal for want of a place");
    assert!(!made("second"));
    // One that turns out long without having asked is not sent either.
    let third = get(&server, &format!("File?size={LONG}"), "");
    assert_eq!(third.status, 503);
    assert_eq!(third.json()["message"], busy);
    assert_dressed(&third, "a refusal for want of a place");
    // A repo waits for the same places. What is short waits for none, nor
    // does a head.
    let did = support::DID;
    let repo = format!("/xrpc/com.atproto.sync.getRepo?did={did}");
    assert_eq!(request(&server, "GET", &repo, "", "").status, 503);
    assert_eq!(get(&server, "File?size=2097152", "").status, 200);
    let head = made_up(&format!("File?size={LONG}"));
    assert_eq!(request(&server, "HEAD", &head, "", "").status, 200);
    // It has the one place while it is sent as well, to a client that does
    // not read, and gives it back when it is done.
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(get(&server, &format!("File?size={LONG}"), "").status, 503);
    let mut first = first;
    assert_eq!(read_reply(&mut first, false).body.len(), LONG);
    until("the place is not given back", || {
        get(&server, &format!("File?size={LONG}"), "").status == 200
    });
    // Having asked for it, it needs no other to be sent.
    until("the place is not given back", || {
        get(&server, &format!("File?size={LONG}&long=1"), "").status == 200
    });
    // One that asked and was short after all gives it back too.
    until("the place is not given back", || {
        get(&server, "File?size=5&long=1", "").status == 200
    });
    until("the place is not given back", || {
        get(&server, &format!("File?size={LONG}"), "").status == 200
    });
}

#[test]
fn while_power_is_short_one_long_answer_is_made_at_a_time() {
    let server = server("thrifty", Limits::default());
    let made_at = support::now() * 1_000_000;
    let store = server.store();
    let wait = "size=5&long=1&slowly=500";
    let both = || {
        let one = unread(&server, &format!("File?{wait}"));
        std::thread::sleep(Duration::from_millis(100));
        let two = get(&server, &format!("File?{wait}"), "").status;
        (read_reply(&mut { one }, false).status, two)
    };
    assert_eq!(both(), (200, 200));
    store.set_power(PowerState::Thrifty, None, made_at).unwrap();
    assert_eq!(both(), (200, 503));
}

#[test]
fn an_archive_is_read_as_it_comes_and_the_connection_goes_on_after_it() {
    let server = server("take", Limits::default());
    let body: Vec<u8> = (0..MOST as usize).map(byte).collect();
    let mut stream = connect(&server);
    let path = made_up("Take");
    let star = "Content-Type: application/vnd.dasl.star\r\n";
    let whole = json!({"bytes": MOST, "sum": sum(&body)});
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{star}Content-Length: {MOST}\r\n\r\n"
    )
    .unwrap();
    for piece in body.chunks(30_000) {
        stream.write_all(piece).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    let reply = read_reply(&mut stream, false);
    assert_eq!((reply.status, reply.json()), (200, whole.clone()));
    assert_dressed(&reply, "an archive taken");
    // The same in chunks, on the same connection.
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{star}Transfer-Encoding: chunked\r\n\r\n"
    )
    .unwrap();
    for piece in body.chunks(30_000) {
        write!(stream, "{:x}\r\n", piece.len()).unwrap();
        stream.write_all(piece).unwrap();
        stream.write_all(b"\r\n").unwrap();
    }
    stream.write_all(b"0\r\n\r\n").unwrap();
    assert_eq!(read_reply(&mut stream, false).json(), whole);
    write!(
        stream,
        "GET {} HTTP/1.1\r\nHost: {HOST}\r\n\r\n",
        made_up("Call")
    )
    .unwrap();
    assert_eq!(read_reply(&mut stream, false).status, 200);
}

/// Sends the head of an archive's request, which asks to be told to go on,
/// and returns what comes before anything more is sent.
fn invited(server: &Server, what: &str, framing: &str) -> (TcpStream, String) {
    let mut stream = connect(server);
    write!(
        stream,
        "POST {} HTTP/1.1\r\nHost: {HOST}\r\nContent-Type: application/vnd.dasl.star\r\n\
         Expect: 100-continue\r\n{framing}\r\n\r\n",
        made_up(what)
    )
    .unwrap();
    let mut got = vec![0; 2000];
    let n = stream.read(&mut got).unwrap();
    got.truncate(n);
    let got = String::from_utf8(got).unwrap();
    (stream, got)
}

#[test]
fn a_client_is_told_to_send_an_archive_only_once_somebody_reads_it() {
    let server = server("invited", Limits::default());
    let (mut stream, got) = invited(&server, "Take", "Content-Length: 5");
    assert_eq!(got, "HTTP/1.1 100 Continue\r\n\r\n");
    stream.write_all(b"\x01\x01\x01\x01\x01").unwrap();
    assert_eq!(
        read_reply(&mut stream, false).json(),
        json!({"bytes": 5, "sum": 5})
    );
    // Refused by the handler or for its length, it is never sent, and the
    // connection ends, since it might be sent all the same.
    let longer = format!("Content-Length: {}", MOST + 1);
    for (what, framing, status) in [
        ("Take?refuse=1", "Content-Length: 5", 400),
        ("Take", longer.as_str(), 413),
    ] {
        let (mut stream, mut got) = invited(&server, what, framing);
        stream.read_to_string(&mut got).unwrap();
        assert!(got.starts_with(&format!("HTTP/1.1 {status} ")), "{got}");
        assert!(
            got.contains("cache-control: private, no-store\r\n"),
            "{got}"
        );
        assert_eq!(got.matches("HTTP/1.1").count(), 1, "{got}");
    }
}

/// Sends all of this and reads until the connection ends.
fn exchange(server: &Server, sent: &[u8]) -> String {
    let mut stream = connect(server);
    // The server may have answered, and gone, before all of it was sent.
    let _ = stream.write_all(sent);
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut got = Vec::new();
    let _ = stream.read_to_end(&mut got);
    String::from_utf8_lossy(&got).into_owned()
}

#[test]
fn a_handlers_word_on_an_archive_that_did_not_all_come_is_not_sent() {
    let server = server("broken", Limits::default());
    let head = |what: &str, framing: &str| {
        format!(
            "POST {} HTTP/1.1\r\nHost: {HOST}\r\n\
             Content-Type: application/vnd.dasl.star\r\n{framing}\r\n\r\n",
            made_up(what)
        )
    };
    // It was cut short: there is nobody to answer.
    let mut cut = head("Take", "Content-Length: 10").into_bytes();
    cut.extend(b"12345");
    assert_eq!(exchange(&server, &cut), "");
    // It went on for longer than is taken, which its length did not say.
    let mut longer = head("Take", "Transfer-Encoding: chunked").into_bytes();
    let size = MOST as usize + 1;
    longer.extend(format!("{size:x}\r\n").bytes());
    longer.extend(vec![b'x'; size]);
    longer.extend(b"\r\n0\r\n\r\n");
    let got = exchange(&server, &longer);
    assert!(got.starts_with("HTTP/1.1 413 "), "{got}");
    assert!(got.contains("PayloadTooLarge"), "{got}");
    // A handler that has read enough is heard, and what is left over is not
    // taken for another request.
    let mut part = head("Take?part=3", "Content-Length: 10").into_bytes();
    part.extend(b"\x01\x01\x01GET / HT");
    part.extend(head("Call", "Content-Length: 0").bytes());
    let got = exchange(&server, &part);
    assert!(got.contains(r#"{"bytes":3,"sum":3}"#), "{got}");
    assert_eq!(got.matches("HTTP/1.1").count(), 1, "{got}");
    assert!(got.contains("connection: close"), "{got}");
}

#[test]
fn a_strangers_body_comes_within_the_time_a_head_has_and_a_members_need_not() {
    let limits = Limits {
        head: Duration::from_millis(400),
        ..Limits::default()
    };
    let server = server("slow", limits);
    let slowly = |what: &str, authorization: &str| {
        let mut stream = connect(&server);
        write!(
            stream,
            "POST {} HTTP/1.1\r\nHost: {HOST}\r\nContent-Type: application/json\r\n\
             {authorization}Content-Length: 6\r\n\r\n",
            made_up(what)
        )
        .unwrap();
        for _ in 0..6 {
            std::thread::sleep(Duration::from_millis(150));
            if stream.write_all(b"1").is_err() {
                break;
            }
        }
        let mut got = vec![0; 2000];
        let n = stream.read(&mut got).unwrap_or(0);
        String::from_utf8_lossy(&got[..n]).into_owned()
    };
    let app = Client::public(3);
    let scope = "atproto transition:generic";
    app.publish(&server.world, scope);
    let access = app.sign_in(&server, scope).access;
    let url = format!("{}{}", support::ORIGIN, made_up("Account"));
    let proof = app.proof("POST", &url, Some(&access), json!({}));
    let authorization = format!("Authorization: DPoP {access}\r\nDPoP: {proof}\r\n");
    std::thread::scope(|scope| {
        let stranger = scope.spawn(|| slowly("Stranger", ""));
        let member = scope.spawn(|| slowly("Account", &authorization));
        assert_eq!(stranger.join().unwrap(), "");
        let member = member.join().unwrap();
        assert!(member.starts_with("HTTP/1.1 200 "), "{member}");
        assert!(member.contains(r#""given":6"#), "{member}");
    });
}

#[test]
fn json_longer_than_is_taken_is_refused_unread_and_the_refusal_is_dressed() {
    let server = server("json", Limits::default());
    let given = |n: usize| post(&server, "Stranger", "", &"1".repeat(n));
    let taken = given(1000);
    assert_eq!(taken.json()["given"], 1000);
    assert_dressed(&taken, "a body taken");
    let refused = given(1001);
    assert_eq!(refused.error(), (413, "PayloadTooLarge".into()));
    assert_dressed(&refused, "a body too long");
}

#[test]
fn an_answer_that_says_when_to_come_back_is_left_as_it_is() {
    let server = server("later", Limits::default());
    let later = get(&server, "Call?answer=later", "");
    assert_eq!(
        (later.status, later.header("retry-after")),
        (503, Some("17"))
    );
    assert_dressed(&later, "later");
    let often = get(&server, "Call?answer=often", "");
    assert_eq!(
        (often.status, often.header("retry-after")),
        (429, Some("60"))
    );
    assert_dressed(&often, "too often");
    assert_dressed(&get(&server, "Call", ""), "an answer");
}

#[test]
fn a_handler_is_told_what_the_head_said_with_each_header_whole() {
    let server = server("call", Limits::default());
    let headers = "Authorization: Atproto-Space-Credential one\r\n\
                   Authorization: Atproto-Space-Credential two\r\n\
                   Atproto-Space-Audience: at://did:web:a.test/space/a.b.c/self\r\n\
                   Signature-Input: a=(\"@method\")\r\nSignature-Input: b=()\r\n\
                   Signature: a=:AA==:\r\nSignature: b=:AA==:\r\n\
                   Accept-Signature: sig=()\r\nX-Forwarded-For: 203.0.113.77\r\n";
    let told = get(&server, "Call?a=b&c=%20", headers).json();
    for (name, value) in [
        ("name", "com.atproto.space.testCall"),
        ("query", "a=b&c=%20"),
        ("caller", "stranger"),
        // Two are never taken for one of them.
        (
            "authorization",
            "Atproto-Space-Credential one, Atproto-Space-Credential two",
        ),
        ("audience", "at://did:web:a.test/space/a.b.c/self"),
        ("input", "a=(\"@method\"), b=()"),
        ("signature", "a=:AA==:, b=:AA==:"),
        ("accept", "sig=()"),
        // The network, which is what is counted.
        ("from", "203.0.113.0"),
    ] {
        assert_eq!(told[name], value, "{name}");
    }
    let told = get(&server, "Call", "").json();
    for name in ["query", "authorization", "audience", "input", "accept"] {
        assert_eq!(told[name], Value::Null, "{name}");
    }
}

#[test]
fn each_kind_of_caller_is_let_in_where_it_belongs_and_nowhere_else() {
    let server = server("who", Limits::default());
    let app = Client::public(4);
    let scope = "atproto transition:generic";
    app.publish(&server.world, scope);
    let session = app.sign_in(&server, scope).access;
    let signed_in = request(
        &server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        "Content-Type: application/json\r\n",
        &json!({"identifier": support::DID, "password": server.app_password}).to_string(),
    );
    let phone = signed_in.json()["accessJwt"].as_str().unwrap().to_owned();
    let phone = format!("Authorization: Bearer {phone}\r\n");
    let credential = "Authorization: atproto-SPACE-credential abc\r\n";
    let service = "Authorization: Bearer a.b.c\r\n";
    let ask = |what: &str, headers: &str| match what {
        "Service" | "Stranger" | "Account" => post(&server, what, headers, "{}"),
        _ => get(&server, what, headers),
    };
    let answer = |reply: Reply| match reply.status {
        200 => reply.json()["caller"].as_str().unwrap().to_owned(),
        status => format!("{status} {}", reply.error().1),
    };
    let own = |what: &str| {
        let method = if what == "Account" { "POST" } else { "GET" };
        let url = format!("{}{}", support::ORIGIN, made_up(what));
        let proof = app.proof(method, &url, Some(&session), json!({}));
        format!("Authorization: DPoP {session}\r\nDPoP: {proof}\r\n")
    };
    let member = support::DID;
    for (what, by_session, by_credential, by_service, by_nothing) in [
        (
            "Reader",
            member,
            "stranger",
            "400 InvalidToken",
            "401 AuthMissing",
        ),
        (
            "Credential",
            "401 MissingJwt",
            "stranger",
            "401 MissingJwt",
            "401 MissingJwt",
        ),
        (
            "Account",
            member,
            "400 InvalidToken",
            "400 InvalidToken",
            "401 AuthMissing",
        ),
    ] {
        assert_eq!(answer(ask(what, &own(what))), by_session, "{what}");
        assert_eq!(answer(ask(what, credential)), by_credential, "{what}");
        assert_eq!(answer(ask(what, service)), by_service, "{what}");
        assert_eq!(answer(ask(what, "")), by_nothing, "{what}");
        // An app password is told the same by each.
        let refused = ask(what, &phone);
        assert_eq!(refused.json()["message"], "Bad token scope", "{what}");
        assert_eq!(answer(refused), "400 InvalidToken", "{what}");
    }
    // Whoever says who they are elsewhere is not asked for it here.
    for headers in [credential, service, ""] {
        assert_eq!(answer(ask("Service", headers)), "stranger");
        assert_eq!(answer(ask("Stranger", headers)), "stranger");
    }
    assert_eq!(answer(ask("Service", &phone)), "400 InvalidToken");
    assert_eq!(answer(ask("Stranger", &phone)), "stranger");
}

#[test]
fn what_may_pass_is_never_refused_as_if_it_would_not() {
    let status = |why: Missing| passing(&why).map(|failure| failure.status);
    assert_eq!(status(Missing::NoTurn(NoTurn::Busy)), Some(503));
    assert_eq!(status(Missing::NoTurn(NoTurn::TooOften)), Some(429));
    let theirs = |why| status(Missing::Theirs(why));
    assert_eq!(theirs(Trouble::Unreachable("why".into())), Some(503));
    assert_eq!(theirs(Trouble::Unfit("it is too large")), None);
    for passes in [408, 425, 429, 500, 502, 503, 504, 530] {
        assert_eq!(theirs(Trouble::Status(passes)), Some(503), "{passes}");
    }
    for stays in [204, 301, 400, 401, 403, 404, 410, 501] {
        assert_eq!(theirs(Trouble::Status(stays)), None, "{stays}");
    }
    // The reason one could not be reached is not for whoever asked.
    let why = Missing::Theirs(Trouble::Unreachable("connecting to 10.0.0.3".into()));
    assert!(!passing(&why).unwrap().message.contains("10.0"));
}

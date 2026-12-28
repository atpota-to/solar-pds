//! What is asked about an account or its server is never passed on to another
//! service: it may have a password in it, and is nobody else's to hear. It is
//! refused with what to do instead, before its body is read. What only looks
//! up something public goes on as before.
//!
//! Every other service there is, is a stand-in on this machine that keeps what
//! it was sent.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, HOST, Reply, Server, connect, read_reply, request};
use serde_json::json;
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// Where a request goes that names no service.
const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
/// Where a report goes that names none.
const REPORTS: &str = "did:plc:ar7c4by46qjdydhdevvrndac#atproto_labeler";
/// A service that somebody gave the server the address of.
const OWN: &str = "did:web:service.example.com#any";
/// The header of a body that is JSON.
const JSON: &str = "Content-Type: application/json\r\n";
/// What must be seen nowhere else.
const SECRET: &str = "the-password-itself";

/// What the reference registers under these names, in its `dist/api`, and this
/// server does not answer.
const REFERENCE_HAS: [&str; 47] = [
    "com.atproto.admin.deleteAccount",
    "com.atproto.admin.disableAccountInvites",
    "com.atproto.admin.disableInviteCodes",
    "com.atproto.admin.enableAccountInvites",
    "com.atproto.admin.getAccountInfo",
    "com.atproto.admin.getAccountInfos",
    "com.atproto.admin.getInviteCodes",
    "com.atproto.admin.getSubjectStatus",
    "com.atproto.admin.sendEmail",
    "com.atproto.admin.updateAccountEmail",
    "com.atproto.admin.updateAccountHandle",
    "com.atproto.admin.updateAccountPassword",
    "com.atproto.admin.updateSubjectStatus",
    "com.atproto.identity.getRecommendedDidCredentials",
    "com.atproto.identity.requestPlcOperationSignature",
    "com.atproto.identity.signPlcOperation",
    "com.atproto.identity.submitPlcOperation",
    "com.atproto.identity.updateHandle",
    "com.atproto.repo.importRepo",
    "com.atproto.repo.listMissingBlobs",
    "com.atproto.server.activateAccount",
    "com.atproto.server.checkAccountStatus",
    "com.atproto.server.confirmEmail",
    "com.atproto.server.createAccount",
    "com.atproto.server.createAppPassword",
    "com.atproto.server.createInviteCode",
    "com.atproto.server.createInviteCodes",
    "com.atproto.server.deactivateAccount",
    "com.atproto.server.deleteAccount",
    "com.atproto.server.getAccountInviteCodes",
    "com.atproto.server.requestAccountDelete",
    "com.atproto.server.requestEmailConfirmation",
    "com.atproto.server.requestEmailUpdate",
    "com.atproto.server.requestPasswordReset",
    "com.atproto.server.reserveKemKey",
    "com.atproto.server.reserveSigningKey",
    "com.atproto.server.resetPassword",
    "com.atproto.server.updateEmail",
    "com.atproto.sync.getBlocks",
    "com.atproto.sync.getCheckout",
    "com.atproto.sync.getHead",
    "com.atproto.temp.checkSignupQueue",
    // The reference has no answer to these either, and passes them on. They
    // are an admin's, or what a server tells a relay.
    "com.atproto.admin.searchAccounts",
    "com.atproto.admin.updateAccountSigningKey",
    "com.atproto.sync.notifyOfUpdate",
    "com.atproto.sync.requestCrawl",
    // One that this server answers, under a name that is not quite its own.
    "com.atproto.server.CreateSession",
];

/// Names that nobody has given a method yet, and the names of some that there
/// are, in capitals.
const OTHERS: [&str; 18] = [
    // The reference passes these on, with an email address, a birth date and a
    // telephone number in two of them.
    "com.atproto.temp.checkHandleAvailability",
    "com.atproto.temp.requestPhoneVerification",
    "com.atproto.temp.addReservedHandle",
    "com.atproto.temp.revokeAccountCredentials",
    "com.atproto.temp.somethingNew",
    "COM.ATPROTO.TEMP.fetchLabels",
    "com.atproto.server.changePasswordToday",
    "com.atproto.admin.somethingNew",
    "com.atproto.repo.renameAll",
    "com.atproto.sync.somethingNew",
    "com.atproto.identity.rotateKeys",
    "com.atproto.server.account.delete",
    "COM.ATPROTO.SERVER.deleteAccount",
    "com.atproto.server.DELETEACCOUNT",
    "Com.Atproto.Server.deleteAccount",
    "COM.atproto.repo.createRecord",
    "com.atproto.identity.ResolveDid",
    "COM.atproto.identity.resolveHandle",
];

/// A server whose other services are all the stand-in, and where to hear the
/// first line of each request that is sent to that.
fn start(name: &str) -> (Server, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (told, heard) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 4096];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut piece).unwrap();
                assert!(n > 0, "the request ended early");
                got.extend_from_slice(&piece[..n]);
            }
            let head = String::from_utf8_lossy(&got).into_owned();
            told.send(head.lines().next().unwrap().to_owned()).unwrap();
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\
                  Connection: close\r\n\r\n{}",
            );
        }
    });
    let services = [APPVIEW, REPORTS, OWN].map(|service| (service, url.clone()));
    let server = oauth_support::start_with(name, Limits::default(), &services);
    (server, heard)
}

/// The header of a session that an app password opened.
fn signed_in(server: &Server) -> String {
    let reply = request(
        server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        JSON,
        &json!({"identifier": HANDLE, "password": server.app_password}).to_string(),
    );
    let token = reply.json()["accessJwt"].as_str().unwrap().to_owned();
    format!("Authorization: Bearer {token}\r\n")
}

/// Checks that a method is refused as one that is not here.
fn not_here(reply: &Reply, what: &str) {
    assert_eq!(
        reply.error(),
        (501, "MethodNotImplemented".into()),
        "{what}"
    );
    let message = reply.json()["message"].as_str().unwrap().to_owned();
    assert!(message.len() > "Method Not Implemented".len(), "{what}");
}

#[test]
fn what_is_asked_about_an_account_is_never_passed_on() {
    let (server, heard) = start("own-methods");
    let token = signed_in(&server);
    let body = json!({"did": DID, "password": SECRET, "token": "x"}).to_string();
    let named = |service: &str| format!("atproto-proxy: {service}\r\n");
    let services = [
        String::new(),
        named(APPVIEW),
        named(OWN),
        // One this server does not know, and one that is no service at all.
        named("did:web:other.example.com#any"),
        named("nobody"),
    ];
    for name in REFERENCE_HAS.iter().chain(&OTHERS) {
        for service in &services {
            for who in ["", token.as_str(), "Authorization: Bearer nonsense\r\n"] {
                let path = format!("/xrpc/{name}");
                let what = format!("{name} {service:?} {who:?}");
                let headers = format!("{service}{who}{JSON}");
                not_here(&request(&server, "POST", &path, &headers, &body), &what);
                let headers = format!("{service}{who}");
                not_here(&request(&server, "GET", &path, &headers, ""), &what);
            }
        }
    }
    // Two that are answered here stay here as well, whatever service they name.
    let body = json!({"name": SECRET}).to_string();
    for service in &services {
        let headers = format!("{service}{token}{JSON}");
        for (method, name, body) in [
            ("GET", "listAppPasswords", ""),
            ("POST", "revokeAppPassword", &body),
        ] {
            let path = format!("/xrpc/com.atproto.server.{name}");
            let reply = request(&server, method, &path, &headers, body);
            assert_eq!(reply.status, 200, "{name} {service:?}");
        }
    }
    assert_eq!(heard.try_iter().collect::<Vec<_>>(), [""; 0]);
}

#[test]
fn an_app_with_leave_to_ask_anything_cannot_have_them_passed_on_either() {
    let (server, heard) = start("own-methods-oauth");
    let client = Client::public(7);
    let scope = "atproto transition:generic rpc:*?aud=did:web:api.bsky.app%23bsky_appview \
                 rpc:*?aud=did:web:service.example.com%23any";
    let access = client.sign_in(&server, scope).access;
    for name in REFERENCE_HAS.iter().chain(&OTHERS) {
        for service in [APPVIEW, OWN] {
            let headers = format!("atproto-proxy: {service}\r\n{JSON}");
            let reply = client.call(&server, &access, "POST", name, &headers, "{}");
            not_here(&reply, name);
        }
    }
    // A token or a proof that is no good is said to be so first, as anywhere:
    // the app then asks again with a good one.
    for (sent, error) in [
        (access.as_str(), "invalid_dpop_proof"),
        ("nonsense", "invalid_token"),
    ] {
        let headers = format!("Authorization: DPoP {sent}\r\n{JSON}");
        for name in ["server.deleteAccount", "repo.importRepo"] {
            let path = format!("/xrpc/com.atproto.{name}");
            let reply = request(&server, "POST", &path, &headers, "{}");
            assert_eq!(reply.error(), (401, error.into()), "{name}");
        }
    }
    assert_eq!(heard.try_iter().collect::<Vec<_>>(), [""; 0]);
}

/// What one server tells another of a space, in an account's name, is said by
/// the server itself. Under the exact names it is answered here.
#[test]
fn what_servers_tell_each_other_of_a_space_goes_out_for_no_app() {
    let (server, heard) = start("own-methods-spaces");
    let token = signed_in(&server);
    for name in [
        "com.atproto.space.NotifyRepoUpdate",
        "COM.ATPROTO.space.notifySpaceUpdate",
        "com.atproto.space.NOTIFYCREDENTIALSREVOKED",
        // This server takes no such word itself, and has no use for it.
        "com.atproto.space.notifySpaceUpdate",
    ] {
        for service in [APPVIEW, OWN] {
            let headers = format!("atproto-proxy: {service}\r\n{token}{JSON}");
            let path = format!("/xrpc/{name}");
            let reply = request(&server, "POST", &path, &headers, "{}");
            not_here(&reply, name);
            assert!(reply.text().contains("itself what happens in a space"));
        }
    }
    assert_eq!(heard.try_iter().collect::<Vec<_>>(), [""; 0]);
}

#[test]
fn a_password_that_is_not_for_here_is_not_even_read() {
    let (server, heard) = start("own-methods-body");
    let token = signed_in(&server);
    let mut stream = connect(&server);
    write!(
        stream,
        "POST /xrpc/com.atproto.server.deleteAccount HTTP/1.1\r\nHost: {HOST}\r\n{token}{JSON}\
         Content-Length: 1000000\r\nExpect: 100-continue\r\n\r\n"
    )
    .unwrap();
    // No word to go on comes first, and nothing is waited for.
    let reply = read_reply(&mut stream, false);
    not_here(&reply, "with a body still to come");
    assert_eq!(reply.header("connection"), Some("close"));
    assert_eq!(heard.try_iter().collect::<Vec<_>>(), [""; 0]);
}

#[test]
fn what_looks_up_something_public_goes_on_as_before() {
    let (server, heard) = start("own-methods-passed-on");
    let token = signed_in(&server);
    let stranger = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    for (method, target) in [
        (
            "GET",
            "com.atproto.identity.resolveHandle?handle=stranger.example.com".to_owned(),
        ),
        (
            "GET",
            format!("com.atproto.repo.getRecord?repo={stranger}&collection=a.b.c&rkey=x"),
        ),
        (
            "GET",
            format!("com.atproto.identity.resolveDid?did={stranger}"),
        ),
        (
            "GET",
            format!("com.atproto.identity.resolveIdentity?identifier={stranger}"),
        ),
        ("POST", "com.atproto.identity.refreshIdentity".to_owned()),
        (
            "GET",
            "com.atproto.sync.getHostStatus?hostname=pds.example.com".to_owned(),
        ),
        ("GET", "com.atproto.sync.listHosts".to_owned()),
        (
            "GET",
            "com.atproto.sync.listReposByCollection?collection=a.b.c".to_owned(),
        ),
        ("POST", "com.atproto.moderation.createReport".to_owned()),
        (
            "GET",
            "com.atproto.label.queryLabels?uriPatterns=x".to_owned(),
        ),
        ("GET", "com.atproto.temp.fetchLabels?since=1".to_owned()),
        (
            "GET",
            "com.atproto.temp.dereferenceScope?scope=ref:example".to_owned(),
        ),
        // Not under any of these names, though it looks like it.
        ("GET", "com.atproto.servers.listAll".to_owned()),
    ] {
        let (headers, body) = match method {
            "POST" => (format!("{token}{JSON}"), "{}"),
            _ => (token.clone(), ""),
        };
        let path = format!("/xrpc/{target}");
        let reply = request(&server, method, &path, &headers, body);
        assert_eq!((reply.status, reply.text()), (200, "{}".into()), "{target}");
        let sent = heard.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(sent, format!("{method} {path} HTTP/1.1"));
    }
}

#[test]
fn a_refusal_says_what_does_the_work_here_if_anything_does() {
    let (server, _heard) = start("own-methods-words");
    let says = |name: &str| {
        let reply = request(&server, "POST", &format!("/xrpc/{name}"), JSON, "{}");
        reply.json()["message"].as_str().unwrap().to_owned()
    };
    for (name, words) in [
        ("server.createAppPassword", "`solarpds app-password`"),
        ("server.createAppPassword", "at /account/passwords"),
        ("server.requestPasswordReset", "at /account/passwords"),
        ("server.requestPasswordReset", "`solarpds password`"),
        ("server.deactivateAccount", "`solarpds deactivate`"),
        ("server.activateAccount", "`solarpds activate`"),
        ("server.requestAccountDelete", "`solarpds delete-account`"),
        ("server.deleteAccount", "`solarpds delete-account`"),
        ("server.requestEmailUpdate", "keeps no email address"),
        ("server.getAccountInviteCodes", "has no invite codes"),
        ("server.createAccount", "`solarpds create-account`"),
        ("server.checkAccountStatus", "`solarpds move-out`"),
        ("identity.signPlcOperation", "`solarpds move-out`"),
        ("identity.updateHandle", "`solarpds plc change`"),
        ("repo.importRepo", "`solarpds move-in`"),
        ("server.createAccount", "`solarpds let-in`"),
        ("identity.signPlcOperation", "`solarpds let-out`"),
        ("sync.requestCrawl", "`solarpds request-crawl`"),
        ("admin.getAccountInfo", "no admin methods"),
        (
            "server.somethingNew",
            "no method com.atproto.server.somethingNew",
        ),
    ] {
        let said = says(&format!("com.atproto.{name}"));
        assert!(said.contains(words), "{name}: {said}");
        // `move-in` and `move-out` show no more than this of what they are told.
        assert!(said.len() <= 300, "{name}: {said}");
    }
    // Capitals make no other words of it.
    assert_eq!(
        says("COM.ATPROTO.server.createAppPassword"),
        says("com.atproto.server.createAppPassword")
    );
    // Each command that is named is one that there is.
    let main = concat!(env!("CARGO_MANIFEST_DIR"), "/../cli/src/main.rs");
    let main = std::fs::read_to_string(main).unwrap();
    let mut named = 0;
    for name in REFERENCE_HAS {
        let said = says(name);
        for command in said.split('`').skip(1).step_by(2) {
            let command = command.strip_prefix("solarpds").unwrap().trim();
            let command = command.split(' ').next().unwrap();
            if !command.is_empty() {
                assert!(main.contains(&format!("\"{command}\" => ")), "{said}");
                named += 1;
            }
        }
    }
    assert!(named > 20, "{named}");
}

//! What this crate says of clients and what they ask for, held to what the
//! reference implementation says of the same.
//!
//! `tests/vectors/oauth/clients.json` has the questions and the reference's
//! answers; its README says how it was made. Where ours answers otherwise it
//! is on purpose, and the case is in one of the lists here with the reason.
//! A case that is listed and answers the same fails too, so the lists stay
//! true.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use serde_json::{Map, Value, json};
use solarpds_oauth::client::{Client, ClientAuth, ClientId, answer_url};
use solarpds_oauth::params::{AuthorizationRequest, BodyKind, OAuthError, Params, ResponseMode};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The document every case about documents is judged at.
const WEB_ID: &str = "https://app.acme.org/oauth-client-metadata.json";

/// Cases that answer otherwise: why, and which.
type Differences = &'static [(&'static str, &'static [&'static str])];

fn vectors() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors/oauth/clients.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Goes through the cases of one section. `judge` gives a case's name, what
/// this crate says of it and what the reference said.
fn compare(section: &str, known: Differences, judge: impl Fn(&Value) -> (String, Value, Value)) {
    let vectors = vectors();
    let cases = vectors[section].as_array().unwrap();
    assert!(cases.len() > 10, "{section} is not all there");
    let mut listed: BTreeSet<&str> = BTreeSet::new();
    for case in known.iter().flat_map(|(_, cases)| *cases) {
        assert!(listed.insert(case), "{case} is listed twice");
    }
    let mut wrong = Vec::new();
    for case in cases {
        let (name, ours, reference) = judge(case);
        match (listed.remove(name.as_str()), ours == reference) {
            (false, true) | (true, false) => {}
            (false, false) => wrong.push(format!(
                "{name:?}\n    ours:      {ours}\n    reference: {reference}"
            )),
            (true, true) => wrong.push(format!("{name:?} is listed and answers the same: {ours}")),
        }
    }
    wrong.extend(listed.iter().map(|name| format!("{name:?} is no case")));
    assert!(wrong.is_empty(), "{section}:\n  {}", wrong.join("\n  "));
}

/// What a refusal is compared by. The words differ: ours say what to do.
fn refused(error: &OAuthError) -> Value {
    json!({ "error": error.code })
}

/// The reference's answer, in the same shape.
fn reference(case: &Value) -> Value {
    match case.get("ok") {
        Some(ok) => json!({ "ok": ok }),
        None if case == "ok" => json!({ "ok": true }),
        None => json!({ "error": case["error"] }),
    }
}

/// What is kept of a client, in the shape the vectors have it.
fn kept(client: &Client) -> Value {
    let auth = match client.auth {
        ClientAuth::None => "none",
        ClientAuth::Keys(_) | ClientAuth::KeysAt(_) => "private_key_jwt",
    };
    json!({ "ok": {
        "redirect_uris": client.redirect_uris,
        "scope": client.scope,
        "refresh": client.refresh,
        "native": client.native,
        "auth": auth,
    }})
}

/// Reads a document as the server would, from the bytes it came in.
fn read_document(document: &Value) -> Result<Client, OAuthError> {
    let bytes = serde_json::to_vec(document).unwrap();
    let document = solarpds_drisl::from_json(&bytes).unwrap();
    let ClientId::Discoverable(at) = ClientId::parse(WEB_ID)? else {
        panic!("{WEB_ID} was taken for an app under development");
    };
    at.read(&document)
}

/// A document or a set of parameters, with a case's changes made to it.
fn changed(base: &Value, case: &Value) -> Value {
    let mut all: Map<String, Value> = base.as_object().unwrap().clone();
    all.extend(case["set"].as_object().unwrap().clone());
    for name in case["drop"].as_array().unwrap() {
        all.remove(name.as_str().unwrap());
    }
    Value::Object(all)
}

/// The id is the client's name in the store and is compared as text with
/// the one in its document, so it has one spelling. The reference reads each
/// of these with a URL library and goes by what comes out.
const CLIENT_IDS: Differences = &[
    (
        "characters a URL has to have encoded, and bad encoding",
        &[
            "https://acme.org/a|b",
            "https://acme.org/a%zz",
            "https://acme.org/a%",
            "http://localhost?scope=atproto+%zz",
            "http://localhost?redirect_uri=http://127.0.0.1/a b",
        ],
    ),
    (
        "hosts that are not written as DNS and certificates have them",
        &[
            "https://ACME.org/a",
            "https://acme.org./a",
            "https://acme..org/a",
            "https://-acme.org/a",
            "https://my_app.acme.org/a",
            "https://ac%6de.org/a",
            "https://b\u{fc}cher.org/a",
            "https://\u{430}pple.com/a",
        ],
    ),
    (
        "an xn-- label that stands for nothing: DNS is left to say that there is no such name",
        &["https://xn--acme.org/a"],
    ),
    (
        "a port: the page names the host alone, and any program on a machine can open one",
        &[
            "https://acme.org:443/a",
            "https://acme.org:8443/a",
            "https://acme.org:/a",
        ],
    ),
    (
        "an empty user name, and an empty fragment",
        &["https://@acme.org/a", "https://acme.org/a#"],
    ),
    (
        "a fragment in a redirect URI, which RFC 6749 forbids",
        &["http://localhost?redirect_uri=http://127.0.0.1/cb%23part"],
    ),
    (
        "other spellings of the two loopback addresses",
        &[
            "http://localhost?redirect_uri=http://127.1/cb",
            "http://localhost?redirect_uri=http://[0:0:0:0:0:0:0:1]/cb",
        ],
    ),
    (
        "the code alone: a redirect URI in an id is part of the id",
        &["http://localhost?redirect_uri=http://me:pw@127.0.0.1/cb"],
    ),
    (
        "the code alone: every local ending has the same one here, and capitals come first",
        &["https://acme.local/a", "https://acme.TEST/a"],
    ),
];

#[test]
fn client_ids_are_read_as_the_reference_reads_them() {
    compare("client_ids", CLIENT_IDS, |case| {
        let id = case["id"].as_str().unwrap();
        let ours = match ClientId::parse(id) {
            Ok(ClientId::Loopback(client)) => kept(&client),
            Ok(ClientId::Discoverable(at)) => {
                assert_eq!(at.url(), id);
                json!({ "ok": { "host": at.host() } })
            }
            Err(error) => refused(&error),
        };
        (id.into(), ours, reference(case))
    });
}

/// Redirect URIs are sent back and compared as they were written, and never
/// tidied, so they have to be tidy.
const REDIRECT_URIS: Differences = &[
    (
        "a fragment, which RFC 6749 forbids",
        &["https://app.acme.org/cb#part", "https://app.acme.org/cb#"],
    ),
    (
        "characters that cannot go in a header as they are",
        &[
            "https://app.acme.org/a b",
            "https://app.acme.org/\u{e9}",
            "https://app.acme.org/cb\r\nset-cookie:a=b",
        ],
    ),
    (
        "a backslash before the path, which looks like another host",
        &["https://app.acme.org\\@evil.org/cb"],
    ),
    (
        "hosts that are neither a domain name as DNS has it nor an address written in full",
        &[
            "https://other.org./cb",
            "https://b\u{fc}cher.org/cb",
            "https://1.2.3/cb",
        ],
    ),
    (
        "an xn-- label that stands for nothing: no browser goes there",
        &["https://xn--other.org/cb"],
    ),
    (
        "for native clients, another spelling of a loopback address",
        &["http://127.1/cb"],
    ),
];

#[test]
fn redirect_uris_are_taken_where_the_reference_takes_them() {
    let bases = vectors()["bases"].clone();
    compare("redirect_uris", REDIRECT_URIS, |case| {
        let uri = &case["uri"];
        let mut ours = json!({});
        let mut theirs = json!({});
        for kind in ["web", "native"] {
            let mut document = bases[kind].clone();
            document["redirect_uris"] = json!([uri]);
            ours[kind] = match read_document(&document) {
                Ok(client) => {
                    assert_eq!(json!(client.redirect_uris), json!([uri]));
                    json!({ "ok": true })
                }
                Err(error) => refused(&error),
            };
            theirs[kind] = reference(&case[kind]);
            // The reference finds some of these faults while it is still
            // reading the document, and has another code for them there.
            // Ours is always the one that says which member is wrong.
            if theirs[kind]["error"] == "invalid_client_metadata" {
                theirs[kind]["error"] = json!("invalid_redirect_uri");
            }
        }
        (uri.as_str().unwrap().into(), ours, theirs)
    });
}

/// Pairs are named by both, with a space between.
const REDIRECT_MATCHES: Differences = &[
    (
        "another spelling of the same place, which the reference's URL library puts right",
        &[
            "http://127.0.0.1/cb http://127.0.0.1:/cb",
            "http://127.0.0.1/cb http://127.0.0.1:3000/a/../cb",
            "http://127.0.0.1/cb http://127.1:3000/cb",
        ],
    ),
    (
        "a loopback port is never compared, by the specification and RFC 8252, 7.3",
        &[
            "http://127.0.0.1:3000/cb http://127.0.0.1:4000/cb",
            "http://127.0.0.1:3000/cb http://127.0.0.1/cb",
            "http://[::1]:3000/cb http://[::1]:3001/cb",
        ],
    ),
];

#[test]
fn a_redirect_uri_matches_where_the_reference_says_it_does() {
    let vectors = vectors();
    let request = |redirect_uri: &str| {
        let mut given = vectors["request"].clone();
        given["redirect_uri"] = json!(redirect_uri);
        let params = Params::read(BodyKind::Json, &serde_json::to_vec(&given).unwrap());
        AuthorizationRequest::read(&params.unwrap()).unwrap()
    };
    compare("redirect_matches", REDIRECT_MATCHES, |case| {
        let registered = case["registered"].as_str().unwrap();
        let asked = case["asked"].as_str().unwrap();
        let mut document = vectors["bases"]["native"].clone();
        document["redirect_uris"] = json!([registered]);
        let client = read_document(&document).unwrap();
        let request = request(asked);
        let ours = match client.check(&request) {
            Ok(()) => true,
            Err(error) => {
                assert_eq!(error.code, "invalid_request");
                false
            }
        };
        let name = format!("{registered} {asked}");
        (name, json!(ours), case["match"].clone())
    });
}

const DOCUMENTS: Differences = &[
    (
        "members this server neither shows, follows nor uses are looked at less closely",
        &[
            "policy_uri with one label",
            "contacts that are not addresses",
            "require_auth_time a string",
            "request_object_signing_alg a number",
            "auth method none with keys that are not",
        ],
    ),
    (
        "this server's own rules for what it fetches: from a public name, by https, on 443",
        &[
            "keys on another port",
            "keys at an address and not a name",
            "keys on this machine",
        ],
    ),
    (
        "ES256 is the one algorithm here, so a client with no such key could never sign in",
        &["an RSA key alone"],
    ),
    (
        "a key for encrypting: the reference takes the client and then none of what it signs",
        &["a key for encrypting"],
    ),
    (
        "the code alone: the one that says which member is wrong",
        &["redirect_uris with one that is bad"],
    ),
];

#[test]
fn documents_are_judged_as_the_reference_judges_them() {
    let bases = vectors()["bases"].clone();
    compare("documents", DOCUMENTS, |case| {
        let document = changed(&bases[case["base"].as_str().unwrap()], case);
        let ours = match read_document(&document) {
            Ok(client) => kept(&client),
            Err(error) => refused(&error),
        };
        let name = case["name"].as_str().unwrap();
        (name.into(), ours, reference(case))
    });
}

#[test]
fn a_document_in_use_is_read_as_the_reference_reads_it() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors/oauth");
    for case in vectors()["real_documents"].as_array().unwrap() {
        let bytes = std::fs::read(folder.join(case["file"].as_str().unwrap())).unwrap();
        let id = case["id"].as_str().unwrap();
        let Ok(ClientId::Discoverable(at)) = ClientId::parse(id) else {
            panic!("{id} is no id");
        };
        let client = at.read(&solarpds_drisl::from_json(&bytes).unwrap());
        assert_eq!(kept(&client.unwrap()), reference(case), "{id}");
    }
}

const REQUESTS: Differences = &[
    (
        "the specification wants a redirect URI given, and every client seen gives it",
        &["only what is needed"],
    ),
    (
        "a scope this server does not know is left out of what is granted, and not here",
        &["scope that nobody knows"],
    ),
    (
        "a form the browser posts needs script on a page, and is not offered",
        &["response_mode form_post"],
    ),
    (
        "neither could match anything later, so it is said at once",
        &[
            "a challenge that is no SHA-256",
            "a thumbprint that is none",
        ],
    ),
    (
        "a DID is a DID: with one that nobody here has, nobody is found",
        &[
            "login_hint a DID of another method",
            "login_hint a DID of the wrong length",
        ],
    ),
    (
        "the code alone: the one RFC 6749 has for it, and the reference for some of them",
        &["response_type unheard of"],
    ),
    (
        "parameters that change nothing here are not looked at",
        &[
            "max_age that is no number",
            "display unheard of",
            "ui_locales that are none",
        ],
    ),
];

#[test]
fn requests_are_judged_as_the_reference_judges_them() {
    let vectors = vectors();
    compare("requests", REQUESTS, |case| {
        let client = &vectors["request_clients"][case["client"].as_str().unwrap()];
        let client = read_document(client).unwrap();
        let given = changed(&vectors["request"], case);
        let judge = |kind, body: Vec<u8>| {
            let request =
                Params::read(kind, &body).and_then(|params| AuthorizationRequest::read(&params))?;
            client.check(&request)?;
            let mut ok = json!({
                "redirect_uri": request.redirect_uri,
                "scope": request.scope,
            });
            if let Some(hint) = &request.login_hint {
                ok["login_hint"] = json!(hint);
            }
            Ok(json!({ "ok": ok }))
        };
        let ours = judge(BodyKind::Form, form(&given)).unwrap_or_else(|error| refused(&error));
        let json = judge(BodyKind::Json, serde_json::to_vec(&given).unwrap());
        let json = json.unwrap_or_else(|error| refused(&error));
        assert_eq!(ours, json, "{case}: a form and JSON");
        let name = case["name"].as_str().unwrap();
        (name.into(), ours, reference(case))
    });
}

/// Writes parameters as a form, with every byte encoded that is not a
/// letter or a digit.
fn form(given: &Value) -> Vec<u8> {
    let mut body = String::new();
    for (name, value) in given.as_object().unwrap() {
        body.push_str(name);
        body.push('=');
        for byte in value.as_str().unwrap().bytes() {
            if byte.is_ascii_alphanumeric() {
                body.push(char::from(byte));
            } else {
                body.push_str(&format!("%{byte:02x}"));
            }
        }
        body.push('&');
    }
    body.into_bytes()
}

/// Answers are named by the redirect URI. Those it lists all have the same
/// parameters added.
const ANSWERS: Differences = &[
    (
        "the redirect URI is not tidied: a browser puts in the slash that is not there",
        &["https://app.acme.org"],
    ),
    (
        "a query that was there already is kept as it was, and not written out again",
        &[
            "https://app.acme.org/cb?x=1&y=&z",
            "https://app.acme.org/cb?x=a%20b&y=a+b",
        ],
    ),
    (
        "a parameter that is replaced goes to the end",
        &["https://app.acme.org/cb?state=old&x=1&code=old&%69ss=old"],
    ),
];

#[test]
fn answers_are_written_as_the_reference_writes_them() {
    compare("answers", ANSWERS, |case| {
        let to = case["redirect_uri"].as_str().unwrap();
        let answer: Vec<(&str, &str)> = case["params"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (pair[0].as_str().unwrap(), pair[1].as_str().unwrap()))
            .collect();
        let url = |mode| {
            let url = answer_url(to, mode, &answer).unwrap();
            assert!(url.bytes().all(|b| matches!(b, b'!'..=b'~')), "{url:?}");
            url
        };
        (
            to.into(),
            json!([url(ResponseMode::Query), url(ResponseMode::Fragment)]),
            json!([case["query"], case["fragment"]]),
        )
    });
}

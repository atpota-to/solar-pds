//! A pushed request, sealed: all it came to, handed back to the client to
//! carry, so that nothing is kept here.
//!
//! OAuth has a client push its request first and send the person along with
//! a short name for it, the `request_uri`. Here the name is the request
//! itself behind a MAC. A stranger can push as many as they like and leave
//! nothing behind, and what comes back is known to be what was checked.
//!
//! What this costs is length. The whole of it has to fit in the address the
//! person's browser opens, so [`authorize_len`] says how long that will be
//! before the client is given it. The answer to a push has it too, and there
//! is a client that takes none over 1,024 bytes. So what an app asks for,
//! which can be long, is not written out: see [`Asked`].

use crate::tokens::{MAC_LEN, Start, mac_over};
use alloc::string::String;
use alloc::vec::Vec;
use hmac::Mac;
use solarpds_drisl::{Decoder, Encoder, Item, sha256};
use solarpds_repo::token::{base64url, from_base64url};

/// How long a pushed request is good for, in seconds: what `expires_in`
/// says in the answer to it.
pub const REQUEST_SECS: u64 = 5 * 60;

/// The longest path and query the server hands out for the authorization
/// page. The server's own limit on a request's first lines is above it, and
/// so must be that of any proxy in front. nginx has 8 KB for the first line
/// unless it is told otherwise.
pub const MAX_AUTHORIZE: usize = 8000;

/// How every sealed request begins, by RFC 9126's example.
const PREFIX: &str = "urn:ietf:params:oauth:request_uri:";

/// How many things a sealed request holds.
const FIELDS: usize = 12;

/// How many bytes of its hash stand for what a client asked for. Nobody
/// gains by putting other scopes with the same hash in those places: the page
/// says what is there when it is made, and that is what is given.
const ASKED_HASH: usize = 16;

/// The scopes a request asks for, by their places in the list its client has
/// of all it may ask for. They have to be in it, word for word. The server
/// has the list again when it needs them: from the client's document, which
/// it reads for the page in any case, or from the client's own id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The hash of what was asked for, cut short. The rest of the list may
    /// change meanwhile.
    hash: [u8; ASKED_HASH],
    /// The place of each scope in it, in the order the client asked.
    places: Vec<u8>,
}

impl Asked {
    /// `asked` by its places in `list`, both with a space between one scope
    /// and the next. `None` if one is not there, or is further on than a
    /// list may be long.
    pub fn of(asked: &str, list: &str) -> Option<Asked> {
        let listed: Vec<&str> = list.split(' ').collect();
        let place = |scope| listed.iter().position(|there| *there == scope);
        let places = asked.split(' ').map(|scope| place(scope)?.try_into().ok());
        Some(Asked {
            hash: text_hash(asked),
            places: places.collect::<Option<_>>()?,
        })
    }

    /// The scopes, as the client asked for them. `None` if they are not where
    /// they were in the list it has by now.
    pub fn text(&self, list: &str) -> Option<String> {
        let listed: Vec<&str> = list.split(' ').collect();
        let scopes = self
            .places
            .iter()
            .map(|place| listed.get(usize::from(*place)).copied());
        let text = scopes.collect::<Option<Vec<_>>>()?.join(" ");
        (text_hash(&text) == self.hash).then_some(text)
    }
}

/// What some scopes are known by.
fn text_hash(scopes: &str) -> [u8; ASKED_HASH] {
    let mut short = [0; ASKED_HASH];
    for (to, from) in short.iter_mut().zip(sha256(scopes.as_bytes())) {
        *to = from;
    }
    short
}

/// The key a client signed in with, for a client that has one. The session
/// is tied to it: no other key of the same client can refresh it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientKey {
    /// The name the client's document gives it.
    pub kid: String,
    /// Its first coordinate, in base64url.
    pub x: String,
    /// Its second coordinate, in base64url.
    pub y: String,
}

/// What a pushed request came to, once everything about it was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// When it stops being good, in seconds by whatever clock the server
    /// judges it by. The seal is good only until the server starts again, so
    /// that can be how long it has been up, which nobody sets.
    pub expires: u64,
    /// Where the answer goes: one of the client's own addresses.
    pub redirect_uri: String,
    /// What the client asks to be allowed.
    pub scope: Asked,
    /// The client's own text, to go back with the answer.
    pub state: Option<String>,
    /// Whether the answer goes after a `#` in the redirect URI, where only
    /// the browser sees it, and not after a `?`.
    pub fragment: bool,
    /// The PKCE challenge: the hash of a secret the client keeps until it
    /// exchanges the code, in base64url.
    pub challenge: String,
    /// The thumbprint of the DPoP key the session is for, if the client
    /// showed or named it.
    pub jkt: Option<String>,
    /// The key the client showed it holds, unless it is a public client.
    pub client_key: Option<ClientKey>,
    /// The handle or DID the person gave the client.
    pub login_hint: Option<String>,
    /// Whether the person must not be asked anything.
    pub prompt_none: bool,
    /// Whether the client's document says it refreshes.
    pub may_refresh: bool,
}

impl Request {
    /// Whether its time is up.
    pub fn is_over(&self, now_secs: u64) -> bool {
        self.expires <= now_secs
    }

    /// The `request_uri` that carries this request for the client called
    /// `client_id`. It opens for no other, so the page can say who asks from
    /// the id beside it.
    pub fn seal(&self, start: &Start, client_id: &str) -> String {
        let mut body = Vec::with_capacity(512);
        self.write(&mut body);
        let mac = mac_over(&start.request, &[client_id.as_bytes(), &body]);
        let mut bytes = mac.finalize().into_bytes().to_vec();
        bytes.append(&mut body);
        let mut uri = String::from(PREFIX);
        uri.push_str(&base64url(&bytes));
        uri
    }

    /// The request a `request_uri` carries, if this server sealed it since
    /// it started, for this client. Whether it is still in time is for
    /// [`Request::is_over`]: the page says which of the two is wrong.
    pub fn open(start: &Start, client_id: &str, request_uri: &str) -> Option<Request> {
        if request_uri.len() > MAX_AUTHORIZE {
            return None;
        }
        let bytes = from_base64url(request_uri.strip_prefix(PREFIX)?)?;
        let (mac, body) = bytes.split_first_chunk::<MAC_LEN>()?;
        mac_over(&start.request, &[client_id.as_bytes(), body])
            .verify_slice(mac)
            .ok()?;
        Request::read(body)
    }

    /// Writes the request as an array, in the order [`Request::read`] reads
    /// it. No names: only the server that wrote it ever reads it, and each
    /// would lengthen the address.
    fn write(&self, body: &mut Vec<u8>) {
        let mut out = Encoder::new(body);
        out.array(FIELDS)
            .int(i64::try_from(self.expires).unwrap_or(i64::MAX))
            .text(&self.redirect_uri)
            .bytes(&self.scope.hash)
            .bytes(&self.scope.places);
        text_or_null(&mut out, self.state.as_deref());
        out.bool(self.fragment).text(&self.challenge);
        text_or_null(&mut out, self.jkt.as_deref());
        match &self.client_key {
            Some(key) => out.array(3).text(&key.kid).text(&key.x).text(&key.y),
            None => out.null(),
        };
        text_or_null(&mut out, self.login_hint.as_deref());
        out.bool(self.prompt_none).bool(self.may_refresh);
    }

    /// Reads what [`Request::write`] wrote, and nothing else.
    fn read(body: &[u8]) -> Option<Request> {
        let mut from = Decoder::new(body);
        if from.array_len().ok()? != FIELDS {
            return None;
        }
        let request = Request {
            expires: from.int().ok()?.try_into().ok()?,
            redirect_uri: from.text().ok()?.into(),
            scope: Asked {
                hash: from.bytes().ok()?.try_into().ok()?,
                places: from.bytes().ok()?.into(),
            },
            state: read_text_or_null(&mut from)?,
            fragment: from.bool().ok()?,
            challenge: from.text().ok()?.into(),
            jkt: read_text_or_null(&mut from)?,
            client_key: match from.next().ok()? {
                Item::Null => None,
                Item::Array(3) => Some(ClientKey {
                    kid: from.text().ok()?.into(),
                    x: from.text().ok()?.into(),
                    y: from.text().ok()?.into(),
                }),
                _ => return None,
            },
            login_hint: read_text_or_null(&mut from)?,
            prompt_none: from.bool().ok()?,
            may_refresh: from.bool().ok()?,
        };
        from.finish().ok()?;
        Some(request)
    }
}

/// Writes `text`, or a null for none.
fn text_or_null(out: &mut Encoder<'_>, text: Option<&str>) {
    match text {
        Some(text) => out.text(text),
        None => out.null(),
    };
}

/// Reads what [`text_or_null`] wrote. The outer `None` is for anything else.
fn read_text_or_null(from: &mut Decoder<'_>) -> Option<Option<String>> {
    match from.next().ok()? {
        Item::Null => Some(None),
        Item::Text(text) => Some(Some(text.into())),
        _ => None,
    }
}

/// How long the path and query are that open the page for a request, as a
/// browser's `URLSearchParams` writes them, which is what the reference
/// client uses: every byte but letters, digits, `*`, `-`, `.` and `_` takes
/// three characters, and a space takes one.
///
/// A client that writes them another way comes to nearly the same. A sealed
/// request holds nothing that anyone would escape but five colons.
pub fn authorize_len(client_id: &str, request_uri: &str) -> usize {
    let written = |text: &str| -> usize {
        text.bytes()
            .map(|byte| match byte {
                b'*' | b'-' | b'.' | b'_' | b' ' => 1,
                _ if byte.is_ascii_alphanumeric() => 1,
                _ => 3,
            })
            .sum()
    };
    "/oauth/authorize?client_id=".len()
        + written(client_id)
        + "&request_uri=".len()
        + written(request_uri)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::{Kept, SessionId};
    use alloc::format;
    use alloc::vec;

    const NOW: u64 = 1_798_000_000;
    const CLIENT: &str = "https://app.example/client-metadata.json";

    fn start() -> Start {
        Start::new(&[2; 32])
    }

    /// The least a request can hold.
    fn bare() -> Request {
        Request {
            expires: NOW + REQUEST_SECS,
            redirect_uri: "https://app.example/callback".into(),
            scope: Asked::of("atproto", "atproto").unwrap(),
            state: None,
            fragment: false,
            challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".into(),
            jkt: None,
            client_key: None,
            login_hint: None,
            prompt_none: false,
            may_refresh: false,
        }
    }

    /// The most.
    fn full() -> Request {
        Request {
            state: Some("a b\u{0}\"é".into()),
            fragment: true,
            jkt: Some("0ZcOCORZNYy-DWpqq30jZyJGHTN0d2HglBV3uiguA4I".into()),
            client_key: Some(ClientKey {
                kid: "k1".into(),
                x: "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU".into(),
                y: "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0".into(),
            }),
            login_hint: Some("alice.example".into()),
            prompt_none: true,
            may_refresh: true,
            ..bare()
        }
    }

    #[test]
    fn a_request_opens_to_what_was_sealed() {
        let start = start();
        let empty = Request {
            state: Some(String::new()),
            login_hint: Some(String::new()),
            ..bare()
        };
        for request in [bare(), full(), empty] {
            let uri = request.seal(&start, CLIENT);
            assert!(uri.starts_with("urn:ietf:params:oauth:request_uri:"));
            assert_eq!(Request::open(&start, CLIENT, &uri), Some(request));
        }
    }

    #[test]
    fn each_part_of_a_request_is_sealed_apart_from_the_others() {
        // Nothing left out of the body, and no two parts changed about.
        let changes: [fn(&mut Request); FIELDS] = [
            |r| r.expires += 1,
            |r| r.redirect_uri.push('x'),
            |r| r.scope.hash[15] += 1,
            |r| r.scope.places.push(0),
            |r| r.state = None,
            |r| r.fragment = false,
            |r| r.challenge.push('x'),
            |r| r.jkt = None,
            |r| r.client_key = None,
            |r| r.login_hint = None,
            |r| r.prompt_none = false,
            |r| r.may_refresh = false,
        ];
        let start = start();
        for change in changes {
            let mut request = full();
            change(&mut request);
            assert_ne!(request, full());
            let uri = request.seal(&start, CLIENT);
            assert_eq!(Request::open(&start, CLIENT, &uri), Some(request));
        }
    }

    #[test]
    fn a_request_opens_for_no_other_client_and_after_no_restart() {
        let uri = full().seal(&start(), CLIENT);
        for other in [
            "",
            "https://app.example/client-metadata.jso",
            "https://evil.example/",
        ] {
            assert_eq!(Request::open(&start(), other, &uri), None);
        }
        let restarted = Start::new(&[3; 32]);
        assert_eq!(Request::open(&restarted, CLIENT, &uri), None);
    }

    #[test]
    fn a_request_with_any_character_changed_or_cut_off_does_not_open() {
        let start = start();
        let uri = bare().seal(&start, CLIENT);
        for at in 0..uri.len() {
            let mut bytes = uri.clone().into_bytes();
            bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
            let changed = String::from_utf8(bytes).unwrap();
            assert_eq!(Request::open(&start, CLIENT, &changed), None, "{at}");
            assert_eq!(Request::open(&start, CLIENT, &uri[..at]), None, "{at}");
        }
        for more in ["A", "AAAA", "=", " "] {
            let longer = format!("{uri}{more}");
            assert_eq!(Request::open(&start, CLIENT, &longer), None);
        }
    }

    #[test]
    fn a_body_that_is_not_quite_a_request_is_refused_though_its_mac_is_good() {
        let start = start();
        let open = |body: &[u8]| {
            let mac = mac_over(&start.request, &[CLIENT.as_bytes(), body]);
            let bytes = [&mac.finalize().into_bytes(), body].concat();
            Request::open(&start, CLIENT, &format!("{PREFIX}{}", base64url(&bytes)))
        };
        let mut body = vec![];
        full().write(&mut body);
        assert_eq!(open(&body), Some(full()));
        for end in 0..body.len() {
            assert_eq!(open(&body[..end]), None, "{end}");
        }
        assert_eq!(open(&[&body[..], b"\xf6"].concat()), None);
        // Every byte changed, one at a time: whatever is still read is
        // another request, written the one way it can be.
        for at in 0..body.len() {
            for to in 0..=255u8 {
                let mut other = body.clone();
                other[at] = to;
                if let Some(request) = Request::read(&other) {
                    let mut again = vec![];
                    request.write(&mut again);
                    assert_eq!(again, other, "{at} {to}");
                }
            }
        }
    }

    #[test]
    fn a_code_or_a_token_is_no_request() {
        let (kept, start) = (Kept::new(&[2; 32]), start());
        let id = SessionId::from_bytes([7; 16]);
        for text in [
            kept.code(&id),
            kept.refresh(&id, 1),
            start.ticket(5, &[9; 32], NOW),
            start.shown(CLIENT, "atproto"),
        ] {
            assert_eq!(Request::open(&start, CLIENT, &text), None);
            let uri = format!("{PREFIX}{text}");
            assert_eq!(Request::open(&start, CLIENT, &uri), None);
        }
    }

    #[test]
    fn a_request_is_good_for_five_minutes() {
        let request = bare();
        assert!(!request.is_over(NOW));
        assert!(!request.is_over(NOW + 299));
        assert!(request.is_over(NOW + 300));
        // A clock put back leaves it good. It ends with the next restart.
        assert!(!request.is_over(0));
    }

    #[test]
    fn a_request_longer_than_any_handed_out_is_not_read() {
        let start = start();
        let long = Request {
            state: Some("x".repeat(MAX_AUTHORIZE)),
            ..bare()
        };
        let uri = long.seal(&start, CLIENT);
        assert!(authorize_len(CLIENT, &uri) > MAX_AUTHORIZE);
        assert_eq!(Request::open(&start, CLIENT, &uri), None);
        // The longest state there may be, in a request that asks for little.
        let state = Request {
            state: Some("x".repeat(1024)),
            ..full()
        };
        let uri = state.seal(&start, CLIENT);
        assert!(authorize_len(CLIENT, &uri) <= MAX_AUTHORIZE);
        assert_eq!(Request::open(&start, CLIENT, &uri), Some(state));
    }

    #[test]
    fn the_length_of_the_address_is_what_url_search_params_makes() {
        // From Node 22: ('/oauth/authorize?' + new URLSearchParams({
        // client_id, request_uri })).length
        for (client_id, request_uri, len) in [
            (CLIENT, "urn:ietf:params:oauth:request_uri:abc-_", 137),
            (
                "http://localhost?scope=atproto%20repo%3A*&redirect_uri=http%3A%2F%2F127.0.0.1%3A5173%2F",
                "urn:ietf:params:oauth:request_uri:AbC_09-",
                206,
            ),
            ("http://localhost/?scope=a+b~*(é)", "", 97),
            ("", "", 40),
        ] {
            assert_eq!(authorize_len(client_id, request_uri), len, "{client_id}");
        }
    }

    #[test]
    fn what_is_asked_for_is_known_by_its_places_and_nothing_else_there() {
        let list = "atproto repo:a.b.c rpc:a.b.d?aud=* repo:a.b.c?action=create";
        for asked in [
            list,
            "atproto",
            "rpc:a.b.d?aud=* atproto",
            "repo:a.b.c atproto repo:a.b.c",
        ] {
            let places = Asked::of(asked, list).unwrap();
            assert_eq!(places.text(list).as_deref(), Some(asked));
            let longer = format!("{list} repo:a.b.e");
            assert_eq!(places.text(&longer).as_deref(), Some(asked));
            for other in ["", "repo:*", &format!("repo:a.b.e {list}")] {
                assert_eq!(places.text(other), None, "{other}");
            }
        }
        for asked in ["", "repo:a.b", "atproto  repo:a.b.c", "atproto repo:a.b.C"] {
            assert_eq!(Asked::of(asked, list), None, "{asked}");
        }
        // As many as a document may list, and one more.
        let list: Vec<String> = (0..257).map(|n| format!("s{n}")).collect();
        let list = list.join(" ");
        assert!(Asked::of("s0 s255", &list).is_some());
        assert_eq!(Asked::of("s0 s256", &list), None);
        // A place that is not in the list, which only this server could have
        // written.
        let mut wrong = Asked::of("s0", "s0").unwrap();
        wrong.places.push(1);
        assert_eq!(wrong.text("s0"), None);
    }

    #[test]
    fn an_app_that_asks_for_a_great_deal_has_an_answer_every_client_reads() {
        // @atcute/oauth-node-client 3.2.0 takes no answer to a push that is
        // over 1,024 bytes. This one asks for as many scopes as one may, and
        // is let be long in the other ways that apps are.
        let list: Vec<String> = (0..100)
            .map(|n| format!("repo:com.example.app.thing{n:02}?action=create"))
            .collect();
        let list = list.join(" ");
        let request = Request {
            redirect_uri: format!("https://app.example/{}", "x".repeat(80)),
            scope: Asked::of(&list, &list).unwrap(),
            state: Some("x".repeat(43)),
            login_hint: Some("did:plc:ewvi7nxzyoun6zhxrhs64oiz".into()),
            ..full()
        };
        let uri = request.seal(&start(), CLIENT);
        let answer = format!("{{\"request_uri\":\"{uri}\",\"expires_in\":300}}");
        assert!((700..800).contains(&answer.len()), "{}", answer.len());
    }
}

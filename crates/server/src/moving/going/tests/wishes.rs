//! Random DIDs, doors and requests, held against what the owner of an account is promised,
//! said here once more and in another way than where it is done: what is signed gives the
//! account to the server of the door and to nobody else, whatever was asked for, and what is
//! refused has a reason to be.

use super::{THERE, p256};
use crate::moving::going::wish::{self, Leaving};
use crate::moving::tests::known::{self, a_key, begin, follow};
use solarpds_drisl::Value;
use solarpds_repo::SigningKey;
use solarpds_repo::plc::{PDS_KIND, PDS_SERVICE, Service, State};
use solarpds_store::{DOOR_BYTES, Destination, Terms};
use solarpds_syntax::Handle;
use solarpds_testkit::Rng;
use solarpds_testkit::plc::Ledger;
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// How many are tried.
const ROUNDS: u64 = 3000;

/// The keys of [`a_key`] as `did:key`s, which take their time to make.
fn k256(n: u8) -> String {
    static KEYS: LazyLock<Vec<String>> =
        LazyLock::new(|| (1..80).map(|n| known::did_key(&a_key(n))).collect());
    KEYS[usize::from(n) - 1].clone()
}

/// The same for the keys of spaces.
fn for_spaces(n: u8) -> String {
    static KEYS: LazyLock<[String; 2]> =
        LazyLock::new(|| [OURS_FOR_SPACES, THEIRS_FOR_SPACES].map(|n| known::did_key(&p256(n))));
    KEYS[usize::from(n == THEIRS_FOR_SPACES)].clone()
}

const OURS_FOR_SPACES: u8 = 45;
const THEIRS_FOR_SPACES: u8 = 62;

/// Something that this server has: two rotation keys, two signing keys and one for spaces.
fn ours() -> Vec<String> {
    let mut ours = Vec::from_iter((40..44).map(k256));
    ours.push(for_spaces(OURS_FOR_SPACES));
    ours
}

/// One of these.
fn one<T: Clone>(rng: &mut Rng, of: &[T]) -> T {
    of[rng.index(of.len())].clone()
}

/// These in another order.
fn mixed<T>(rng: &mut Rng, mut of: Vec<T>) -> Vec<T> {
    for at in (1..of.len()).rev() {
        of.swap(at, rng.index(at + 1));
    }
    of
}

fn service(kind: &str, endpoint: &str) -> Service {
    Service {
        kind: kind.into(),
        endpoint: endpoint.into(),
    }
}

/// What a DID may be that names this server: with keys of others above and below ours.
fn a_state(rng: &mut Rng) -> State {
    let mut others = mixed(rng, Vec::from_iter((1..10).map(k256)));
    others.truncate(rng.index(5));
    let mut rotation = others;
    let place = rng.index(rotation.len() + 1);
    rotation.insert(place, k256(40));
    if rotation.len() < 5 && rng.chance(1, 5) {
        rotation.insert(rng.index(rotation.len() + 1), k256(41));
    }
    let mut state = State {
        rotation_keys: rotation,
        verification_methods: vec![("atproto".into(), k256(42))],
        also_known_as: Vec::new(),
        services: vec![(
            PDS_SERVICE.into(),
            service(PDS_KIND, "https://pds.example.com"),
        )],
    };
    if rng.chance(2, 3) {
        let spaces = ("atproto_kem".into(), for_spaces(OURS_FOR_SPACES));
        state.verification_methods.push(spaces);
    }
    if rng.chance(1, 3) {
        let label = ("atproto_label".into(), k256(46));
        state.verification_methods.push(label);
        let labeler = service("AtprotoLabeler", "https://label.example.org");
        state.services.push(("atproto_labeler".into(), labeler));
    }
    for name in [
        "at://me.example.org",
        "https://me.example.org",
        "at://old.example.org",
    ] {
        if rng.chance(2, 3) {
            state.also_known_as.push(name.into());
        }
    }
    crate::identity::canonical(&state)
}

/// What the owner may say of a door.
fn some_terms(rng: &mut Rng, state: &State) -> Terms {
    let handles = [None, Some("me.example.org"), Some("me.new.example.net")];
    let mut drop_keys = state.rotation_keys.clone();
    drop_keys.retain(|_| rng.chance(1, 6));
    Terms {
        to: Some(Destination {
            address: "http://127.0.0.1:7".into(),
            in_did: THERE.into(),
            server: "did:web:new.example.net".into(),
        }),
        handle: one(rng, &handles).map(str::to_owned),
        directory: String::new(),
        recovery_keys: Vec::new(),
        drop_keys,
        leave_missing_blobs: false,
        replace_posts: false,
        most: DOOR_BYTES,
    }
}

/// What a tool may ask for, mostly with something right in it.
fn a_wish(rng: &mut Rng, state: &State) -> State {
    let mut keys = state.rotation_keys.clone();
    keys.retain(|key| rng.chance(3, 4) && !(ours().contains(key) && rng.chance(9, 10)));
    for n in 60..66 {
        if rng.chance(1, 4) {
            keys.push(k256(n));
        }
    }
    if rng.chance(1, 8) {
        keys.extend(keys.first().cloned());
    }
    if rng.chance(1, 25) {
        keys.push(one(rng, &["", "did:key:z", "did:plc:abc"]).into());
    }
    if rng.chance(1, 2) {
        keys = mixed(rng, keys);
    }
    let mut wish = State {
        rotation_keys: keys,
        verification_methods: Vec::new(),
        also_known_as: Vec::new(),
        services: Vec::new(),
    };
    let signing = match rng.index(12) {
        0 => None,
        1 => Some(one(rng, &ours())),
        2 => Some("nonsense".into()),
        _ => Some(k256(61)),
    };
    let methods = &mut wish.verification_methods;
    methods.extend(signing.map(|key| ("atproto".into(), key)));
    let spaces = match rng.index(6) {
        0 | 1 => None,
        2 => Some(for_spaces(OURS_FOR_SPACES)),
        3 if rng.chance(1, 3) => Some("nonsense".into()),
        _ => Some(for_spaces(THEIRS_FOR_SPACES)),
    };
    methods.extend(spaces.map(|key| ("atproto_kem".into(), key)));
    if rng.chance(1, 4) {
        methods.push(("atproto_label".into(), k256(77)));
    }
    let kind = if rng.chance(1, 20) { "Other" } else { PDS_KIND };
    let endpoints = [
        THERE,
        THERE,
        THERE,
        THERE,
        THERE,
        "https://NEW.example.net/",
        "https://pds.example.com",
        "https://evil.example",
        "https://new.example.net.evil.example",
    ];
    if rng.chance(9, 10) {
        let endpoint = one(rng, &endpoints);
        let pds = service(kind, endpoint);
        wish.services.push((PDS_SERVICE.into(), pds));
    }
    if rng.chance(1, 4) {
        let evil = service("AtprotoLabeler", "https://evil.example");
        wish.services.push(("atproto_labeler".into(), evil));
    }
    for name in [
        "https://evil.example",
        "at://ME.new.example.net",
        "at://me.example.org",
        "at://no handle",
        "at://evil.example",
    ] {
        if rng.chance(1, 3) {
            wish.also_known_as.push(name.into());
        }
    }
    wish
}

fn named<'a, T>(all: &'a [(String, T)], name: &str) -> Option<&'a T> {
    all.iter()
        .find(|(there, _)| there == name)
        .map(|(_, it)| it)
}

fn without<T: Clone>(all: &[(String, T)], names: &[&str]) -> Vec<(String, T)> {
    let others = all
        .iter()
        .filter(|(name, _)| !names.contains(&name.as_str()));
    others.cloned().collect()
}

fn is_key(key: &str) -> bool {
    solarpds_repo::PublicKey::from_did_key(key).is_ok()
}

/// The handle that a request names, if it is one.
fn handle_of(wish: &State) -> Option<String> {
    let mut names = wish.also_known_as.iter();
    let handle = names.find_map(|name| name.strip_prefix("at://"))?;
    Handle::new(handle)
        .is_ok()
        .then(|| handle.to_ascii_lowercase())
}

/// Why nothing may be signed for this, if so.
fn against(state: &State, terms: &Terms, wish: &State) -> Option<&'static str> {
    let ours = ours();
    let is_ours = |key: &&String| ours.contains(key);
    if let Some(pds) = named(&wish.services, PDS_SERVICE) {
        if pds.endpoint.to_ascii_lowercase().trim_end_matches('/') != THERE {
            return Some("another server");
        }
        if pds.kind != PDS_KIND {
            return Some("no server for accounts");
        }
    }
    let signing = named(&wish.verification_methods, "atproto");
    if signing.is_none_or(|key| is_ours(&key) || !is_key(key)) {
        return Some("no signing key of the new server's");
    }
    let spaces = named(&wish.verification_methods, "atproto_kem");
    if spaces.is_some_and(|key| !is_key(key)) {
        return Some("a key for spaces that is none");
    }
    if let (Some(given), Some(asked)) = (&terms.handle, handle_of(wish))
        && *given != asked
    {
        return Some("another handle");
    }
    if wish
        .rotation_keys
        .iter()
        .any(|key| is_ours(&key) || !is_key(key))
    {
        return Some("a rotation key that is ours or none");
    }
    let there = BTreeSet::from_iter(&state.rotation_keys);
    let new = BTreeSet::from_iter(&wish.rotation_keys);
    let new = new.difference(&there).count();
    if new > 3 {
        return Some("too many new keys");
    }
    let stays = |key: &&String| !is_ours(key) && !terms.drop_keys.contains(key);
    let mut above = state.rotation_keys.iter().take_while(|key| !is_ours(key));
    if !above.any(|key| stays(&key)) {
        return Some("nobody who could have it back");
    }
    let staying = state.rotation_keys.iter().filter(stays).count();
    (staying + new > 5).then_some("too many keys")
}

/// Holds what comes of a wish against what is promised.
fn is_as_promised(state: &State, terms: &Terms, wish: &State, comes: &State) {
    let ours = ours();
    // It is at the server of the door, with that one's keys.
    let pds = named(&comes.services, PDS_SERVICE).unwrap();
    assert_eq!(
        pds.endpoint.to_ascii_lowercase().trim_end_matches('/'),
        THERE
    );
    assert_eq!(pds.kind, PDS_KIND);
    let method = |of: &State, name| named(&of.verification_methods, name).cloned();
    assert_eq!(method(comes, "atproto"), method(wish, "atproto"));
    let spaces = method(wish, "atproto_kem").filter(|key| !ours.contains(key));
    assert_eq!(method(comes, "atproto_kem"), spaces);
    // Nothing of this server is in it anywhere.
    let said = format!("{comes:?}");
    assert!(!ours.iter().any(|key| said.contains(key.as_str())));
    assert!(!said.contains("pds.example.com"));
    // Nothing else is another than it was, or there that was not.
    let others = |of: &State| {
        (
            without(&of.verification_methods, &["atproto", "atproto_kem"]),
            without(&of.services, &[PDS_SERVICE]),
        )
    };
    assert_eq!(others(comes), others(state));

    // The handle is the owner's word, or else the tool's, or else as it was.
    let given = terms.handle.clone().or_else(|| handle_of(wish));
    match given {
        None => assert_eq!(comes.also_known_as, state.also_known_as),
        Some(handle) => {
            let name = format!("at://{handle}");
            assert_eq!(comes.also_known_as[0], name);
            let was = state.handle().map(|handle| format!("at://{handle}"));
            let rest = state.also_known_as.iter();
            let rest = rest.filter(|other| **other != name && Some(*other) != was.as_ref());
            assert_eq!(comes.also_known_as[1..], Vec::from_iter(rest.cloned()));
        }
    }

    // Everybody's key is there who had one and was not to lose it, once, and no more than
    // three others, which were asked for.
    let keys = &comes.rotation_keys;
    assert!(keys.len() <= 5);
    assert_eq!(BTreeSet::from_iter(keys).len(), keys.len());
    let stays = |key: &&String| !ours.contains(key) && !terms.drop_keys.contains(key);
    let old = Vec::from_iter(state.rotation_keys.iter().filter(stays));
    assert!(old.iter().all(|key| keys.contains(key)));
    let is_new = |key: &&String| !state.rotation_keys.contains(key);
    let new = Vec::from_iter(keys.iter().filter(is_new));
    assert_eq!(new.len() + old.len(), keys.len());
    assert!(new.len() <= 3 && new.iter().all(|key| wish.rotation_keys.contains(key)));
    // Whoever stood above this server still stands above whoever did not.
    let above = state
        .rotation_keys
        .iter()
        .take_while(|key| !ours.contains(key));
    let above = BTreeSet::from_iter(above.filter(stays));
    assert!(!above.is_empty());
    let first = BTreeSet::from_iter(keys.iter().take(above.len()));
    assert_eq!(first, above);
    // Where the tool names the same keys, it is its order if that is so, and else as they
    // were, with the new ones in this server's place.
    let mut asked: Vec<&String> = Vec::new();
    for key in &wish.rotation_keys {
        if !asked.contains(&key) {
            asked.push(key);
        }
    }
    if Vec::from_iter(keys) != asked {
        assert_eq!(
            Vec::from_iter(keys.iter().filter(|key| old.contains(key))),
            old
        );
        assert!(
            keys[above.len()..]
                .iter()
                .take(new.len())
                .all(|key| new.contains(&key))
        );
    }
}

#[test]
fn whatever_is_asked_for_only_the_new_server_gets_the_account() {
    let mut rng = Rng::new(26);
    let (mut signed, mut refused) = (0, BTreeSet::new());
    for round in 0..ROUNDS {
        let state = a_state(&mut rng);
        let terms = some_terms(&mut rng, &state);
        let wish = a_wish(&mut rng, &state);
        // As it comes over the network.
        let wish = wish::of(wish.operation(None)).unwrap();
        let leaving = Leaving {
            from: state.pds(),
            to: terms.to.as_ref().unwrap(),
            terms: &terms,
            ours: ours(),
        };
        let comes = leaving.state(&state, &wish);
        let context = format!("round {round}: {state:?}\n{terms:?}\n{wish:?}\n{comes:?}");
        match (comes, against(&state, &terms, &wish)) {
            (Err(_), Some(why)) => {
                refused.insert(why);
            }
            (Ok(comes), None) => {
                println!("{context}");
                is_as_promised(&state, &terms, &wish, &comes);
                signed += 1;
                // The order that a tool sees is the one that the directory gives back.
                assert_eq!(comes, crate::identity::canonical(&comes));
            }
            (_, why) => panic!("{why:?}: {context}"),
        }
    }
    assert!(signed > ROUNDS / 10, "{signed}");
    assert_eq!(refused.len(), 9, "{refused:?}");
}

/// What the strict directory makes of it: it takes what is signed, and lets the owner undo
/// it, and nobody below.
#[test]
fn what_is_signed_is_taken_and_can_be_undone_by_the_owner_alone() {
    let mut rng = Rng::new(27);
    let mut taken = 0;
    while taken < 60 {
        let mut state = a_state(&mut rng);
        state.rotation_keys.insert(0, k256(10));
        state.rotation_keys.truncate(5);
        let mut terms = some_terms(&mut rng, &state);
        terms.drop_keys.retain(|key| *key != state.rotation_keys[0]);
        let wish = a_wish(&mut rng, &state);
        let ours_in = |state: &State| state.rotation_keys.contains(&k256(40));
        if !ours_in(&state) || against(&state, &terms, &wish).is_some() {
            continue;
        }
        let leaving = Leaving {
            from: state.pds(),
            to: terms.to.as_ref().unwrap(),
            terms: &terms,
            ours: ours(),
        };
        let comes = leaving.state(&state, &wish).unwrap();
        let (owner, server) = (a_key(10), a_key(40));
        let mut ledger = Ledger::default();
        let did = begin(
            &mut ledger,
            &owner,
            &server,
            "https://x.test",
            &a_key(1),
            None,
        );
        let log = ledger.log(&did);
        ledger.take_good(&did, &follow(&log, &owner, &state));
        let log = ledger.log(&did);
        ledger.take_good(&did, &follow(&log, &server, &comes));
        assert_eq!(ledger.state(&did).unwrap(), comes);
        // Whoever came with the move cannot have it stay against the owner.
        let undoes = |by: &SigningKey| follow(&log, by, &state);
        let new = |key: &&String| !state.rotation_keys.contains(key);
        if comes.rotation_keys.iter().any(|key| new(&key)) {
            for n in 60..66 {
                ledger.take(&did, &undoes(&a_key(n))).unwrap_err();
            }
        }
        ledger.take_good(&did, &undoes(&owner));
        assert_eq!(ledger.state(&did).unwrap(), state);
        taken += 1;
    }
}

/// What a body leaves out, or gives as nothing, it says nothing of.
#[test]
fn a_request_may_leave_out_what_it_has_no_wish_for() {
    let nothing = Value::Map(Default::default());
    let wish = wish::of(nothing).unwrap();
    assert!(wish.rotation_keys.is_empty() && wish.also_known_as.is_empty());
    assert!(wish.verification_methods.is_empty() && wish.services.is_empty());
    assert!(wish::of(Value::Array(Vec::new())).is_err());
    let mut body = solarpds_drisl::Map::new();
    body.insert("rotationKeys".into(), Value::Text("did:key:z".into()));
    assert!(wish::of(Value::Map(body)).is_err());
}

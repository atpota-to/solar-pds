//! An app that asks for something in atproto's spaces, from the request it
//! pushes to the page a person reads and what it is given: whose spaces, of
//! which type, what the type is for, and what this server cannot do for the
//! account yet.
//!
//! What each scope means is tried beside the code that reads it. The pages
//! were looked at in a real browser by hand.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
#[path = "oauth_support/publisher.rs"]
mod publisher;

use oauth_support::{
    CALLBACK, Client, DID, HANDLE, Reply, Server, add_account, form, now, request, start,
};
use publisher::{COLLECTION, Publisher, repo, stored};
use serde_json::{Value, json};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::Trouble;
use std::sync::atomic::{AtomicU8, Ordering};

/// What a browser sends with a form.
const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://pds.test\r\nSec-Fetch-Site: same-origin\r\n";
/// The type of space of most of these.
const ALBUM: &str = "net.example.album";
/// What simcluster.net asks for at each sign-in, as it asks for it.
const SIMCLUSTER: &str = include_str!("../../../tests/vectors/oauth/simcluster-scope.txt");
/// Who keeps the spaces it asks for.
const GROUP: &str = "did:plc:abqp36iodrdpajuied3h3spq";
/// What is on a page only when spaces are not switched on for the account.
const SHUT: &str = "<p class=\"care\">Spaces are not switched on for this account yet.";

/// Puts all that leads to a lexicon where it is looked for.
fn put(server: &Server, publisher: &Publisher, nsid: &str) {
    for (at, what) in publisher.answers(nsid) {
        server.world.put(&at, what);
    }
}

/// Publishes a type of space for these collections.
fn publish_type(server: &Server, nsid: &str, title: &str, collections: Value) -> Publisher {
    let mut publisher = Publisher::new("did:plc:pppppppppppppppppppppppp", "pds.example.net");
    publisher.publish_type(nsid, title, collections);
    put(server, &publisher, nsid);
    publisher
}

/// An app nobody has heard of. The server remembers what an app says of
/// itself, and lets one in once for each question it asks.
fn stranger() -> Client {
    static COUNT: AtomicU8 = AtomicU8::new(1);
    let n = COUNT.fetch_add(1, Ordering::SeqCst);
    Client {
        id: format!("https://app{n}.example.com/client.json"),
        ..Client::public(n)
    }
}

/// An app with a document that lets it ask for this.
fn app(server: &Server, scope: &str) -> Client {
    let app = stranger();
    app.publish(&server.world, scope);
    app
}

/// The address the app opens once its request was taken.
fn pushed(server: &Server, app: &Client, scope: &str, more: &[(&str, &str)]) -> String {
    let reply = app.push(server, scope, more);
    assert_eq!(reply.status, 201, "{}", reply.text());
    let request_uri = reply.json()["request_uri"].as_str().unwrap().to_owned();
    let query = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
    format!("/oauth/authorize?{query}")
}

/// Opens an address as a browser would from another site.
fn open(server: &Server, address: &str) -> Reply {
    request(server, "GET", address, "Sec-Fetch-Site: cross-site\r\n", "")
}

/// The page for an app that asks for this.
fn page(server: &Server, scope: &str) -> String {
    let page = open(server, &pushed(server, &app(server, scope), scope, &[]));
    assert_eq!(page.status, 200, "{}", page.text());
    page.text()
}

/// Presses Allow as the account's owner, with what the page has in its hidden
/// fields.
fn allow(server: &Server, page: &Reply) -> Reply {
    let text = page.text();
    let mut fields = vec![
        ("handle", HANDLE.to_owned()),
        ("password", server.password.clone()),
        ("action", "allow".to_owned()),
    ];
    for name in ["client_id", "request_uri", "shown"] {
        let at = text.split(&format!("name=\"{name}\" value=\"")).nth(1);
        let value = at.unwrap().split('"').next().unwrap();
        fields.push((name, value.replace("&amp;", "&")));
    }
    let fields: Vec<(&str, &str)> = fields.iter().map(|(n, v)| (*n, v.as_str())).collect();
    request(server, "POST", "/oauth/authorize", FORM, &form(&fields))
}

/// What an app was given that came back from Allow.
fn given(server: &Server, app: &Client, allowed: &Reply) -> String {
    assert_eq!(allowed.status, 303, "{}", allowed.text());
    let location = allowed.header("location").unwrap();
    let code = location.split("?code=").nth(1).unwrap();
    let code = code.split('&').next().unwrap();
    let tokens = app.exchange(server, code);
    tokens.json()["scope"].as_str().unwrap().to_owned()
}

/// Has the server forget what it has read of every type of space, of which
/// it remembers 16.
fn forget_types(server: &Server) {
    let scopes: Vec<String> = (0..16).map(|n| format!("space:org.example.t{n}")).collect();
    let app = Client {
        id: "https://types.example.org/client.json".into(),
        ..Client::public(1)
    };
    app.publish(&server.world, &format!("atproto {}", scopes.join(" ")));
    for (n, scope) in scopes.iter().enumerate() {
        let fields = form(&[
            ("client_id", &app.id),
            ("response_type", "code"),
            ("redirect_uri", CALLBACK),
            ("scope", &format!("atproto {scope}")),
            ("code_challenge", &app.challenge()),
            ("code_challenge_method", "S256"),
        ]);
        let from = format!("X-Forwarded-For: 203.0.{n}.1\r\n{FORM}");
        let refused = request(server, "POST", "/oauth/par", &from, &fields);
        assert_eq!(refused.error(), (400, "invalid_scope".into()));
    }
}

#[test]
fn a_real_apps_spaces_are_on_the_page_in_plain_words() {
    let server = start("spaces-simcluster");
    let nsid = "org.atgrp.authParticipate";
    let set = std::fs::read(format!(
        "{}/../../tests/vectors/oauth/permission-sets/{nsid}.json",
        env!("CARGO_MANIFEST_DIR")
    ));
    let set: Value = serde_json::from_slice(&set.unwrap()).unwrap();
    let mut publisher = Publisher::new("did:plc:pppppppppppppppppppppppp", "pds.example.net");
    publisher.put(&format!("{COLLECTION}/{nsid}"), stored(&set["value"]));
    put(&server, &publisher, nsid);
    let page = page(&server, SIMCLUSTER.trim_end());
    let own = page.find("<h3>Reach your own spaces</h3>").unwrap();
    let shared = page
        .find("<h3>Reach spaces you share with others</h3>")
        .unwrap();
    assert!(shared < own);
    for line in [
        format!(
            "<li>The net.simcluster.rooms space called &quot;self&quot; kept by {GROUP}: read \
             everything its members put there; create, change and delete your own records there \
             (net.simcluster.answer, net.simcluster.ballot, net.simcluster.drawing, \
             net.simcluster.experiment, net.simcluster.message, net.simcluster.note, \
             net.simcluster.poll, net.simcluster.presence and 5 more)</li>"
        ),
        format!(
            "<li>The at.redth.forum space called &quot;self&quot; kept by {GROUP}: read \
             everything its members put there; create, change and delete your own records there \
             (at.redth.forum.comment, at.redth.forum.post, at.redth.forum.vote)</li>"
        ),
        "<li>Your own net.simcluster.settings space called &quot;self&quot;: read everything its \
         members put there; create, change and delete your own records there \
         (net.simcluster.preferences); make it; see its settings and who is in it</li>"
            .into(),
    ] {
        assert!(page.contains(&line), "{line}\n{page}");
    }
    assert!(!page.contains("Asked for, but not given"), "{page}");
    // It writes in the group's spaces, and nobody has switched them on here.
    assert!(page.contains(SHUT));
}

#[test]
fn what_a_type_is_for_is_said_on_the_page_and_stays_with_what_was_given() {
    let server = start("spaces-frozen");
    let listed = json!(["org.other.caption", "net.example.photo"]);
    publish_type(&server, ALBUM, "Photo albums", listed);
    let scope = format!("atproto space:{ALBUM}?authority=*&action=create");
    let app = app(&server, &scope);
    let page = open(&server, &pushed(&server, &app, &scope, &[]));
    let text = page.text();
    assert!(
        text.contains(
            "<li>Every net.example.album space you are in, and those you join later: create your \
             own records there (net.example.photo, org.other.caption)</li>"
        ),
        "{text}"
    );
    let said = text.split("<section class=\"set\">").nth(1).unwrap();
    assert!(said.starts_with("<h3><code>net.example.album</code></h3>"));
    assert!(
        said.contains(
            " kept by example.net. They call it:</p><blockquote>Photo albums</blockquote>"
        )
    );
    // Folded away is what it asked for, letter for letter.
    let exact = text.split("<summary>Exactly what it asked for").nth(1);
    assert!(exact.unwrap().contains(&format!(
        "<code>space:{ALBUM}?authority=*&amp;action=create</code>"
    )));

    // The publisher adds one after the person has agreed.
    let allowed = allow(&server, &page);
    publish_type(
        &server,
        ALBUM,
        "Photo albums",
        json!(["net.example.secret"]),
    );
    forget_types(&server);
    let wanted = "atproto space:net.example.album?authority=*&collection=net.example.photo\
                  &collection=org.other.caption&action=create";
    assert_eq!(given(&server, &app, &allowed), wanted);
}

#[test]
fn a_type_that_changed_after_the_page_was_made_is_shown_again() {
    let server = start("spaces-changed");
    publish_type(&server, ALBUM, "Albums", json!(["net.example.photo"]));
    let scope = format!("atproto space:{ALBUM}");
    let app = app(&server, &scope);
    let page = open(&server, &pushed(&server, &app, &scope, &[]));
    publish_type(&server, ALBUM, "Albums", json!(["net.example.secret"]));
    forget_types(&server);
    let again = allow(&server, &page);
    assert_eq!(again.status, 400);
    let text = again.text();
    assert!(text.contains("What this app would be given has changed since"));
    assert!(text.contains("your own records there (net.example.secret)"));
    let given = given(&server, &app, &allow(&server, &again));
    assert_eq!(given, format!("{scope}?collection=net.example.secret"));
}

#[test]
fn a_type_that_cannot_be_read_is_refused_aloud_and_on_the_page() {
    let server = start("spaces-away");
    let scope = format!("atproto space:{ALBUM}");
    let app = app(&server, &scope);
    let refused = app.push(&server, &scope, &[]);
    assert_eq!(refused.error(), (400, "invalid_scope".into()));
    let why = refused.json()["error_description"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        why.starts_with("the space type net.example.album could not be read: a server"),
        "{why}"
    );
    // One that says what it would write needs no declaration.
    let says =
        format!("atproto space:{ALBUM}?collection=net.example.photo space:{ALBUM}?action=read");
    let other = self::app(&server, &says);
    server.world.asked();
    pushed(&server, &other, &says, &[]);
    assert_eq!(server.world.asked(), [other.id]);

    // It was there when the app asked, and is not when the page is made.
    let kind = "net.example.diary";
    let publisher = publish_type(&server, kind, "Diaries", json!(["net.example.entry"]));
    let scope = format!("atproto space:{kind}");
    let third = self::app(&server, &scope);
    let address = pushed(&server, &third, &scope, &[]);
    forget_types(&server);
    server
        .world
        .fail(&publisher.proof_url(kind), Trouble::Status(500));
    let page = open(&server, &address);
    assert_eq!(page.status, 503);
    let text = page.text();
    for words in [
        "The app asks to write in spaces of a certain type.",
        "the space type net.example.diary could not be read: a server it is kept on answered 500",
        "Try again</a>",
    ] {
        assert!(text.contains(words), "{words}: {text}");
    }
}

#[test]
fn a_type_that_lists_nothing_is_said_to_give_nothing_to_write() {
    let server = start("spaces-empty");
    publish_type(&server, ALBUM, "Albums", json!([]));
    let text = page(&server, &format!("atproto space:{ALBUM}"));
    assert!(text.contains(
        "<li>Your own net.example.album spaces: read everything their members put there; see \
         their settings and who is in them</li>"
    ));
    assert!(text.contains("there is nothing on it, so that lets it write nothing."));
}

#[test]
fn every_space_there_is_is_a_warning_set_apart() {
    let server = start("spaces-every");
    let every = page(
        &server,
        "atproto space:*?authority=*&collection=*&manage=delete",
    );
    let at = every.find("<h3>Reach every space you are in</h3>").unwrap();
    let rest = &every[at..];
    assert!(rest.contains("All of them, in any app, and those you join later: read everything"));
    assert!(rest.contains(
        "for those you keep yourself, see their settings and who is in them; delete them for \
         everyone in them"
    ));
    let note = rest.find("</ul><p class=\"care\">").unwrap();
    assert!(rest[note..].contains("Few apps need it.</p>"));
    // Your own, whatever their type, are not everyone's.
    let own = page(&server, "atproto space:*?collection=*");
    assert!(!own.contains("Reach every space you are in"));
    assert!(own.contains("<li>All your own spaces: "));
}

#[test]
fn what_strangers_wrote_of_spaces_is_text_and_is_cut_short() {
    let server = start("spaces-hostile");
    let title = format!(
        "</blockquote><script>alert(1)</script>\u{202e}{}",
        "x".repeat(300)
    );
    let many: Vec<String> = (0..200).map(|n| format!("net.example.n{n:03}")).collect();
    publish_type(&server, ALBUM, &title, json!(many));
    let key = "~".repeat(400);
    let scope = format!("atproto space:{ALBUM}?skey={key}&authority=* space:{ALBUM}?skey=<b>");
    let text = page(&server, &scope);
    for harm in ["<script", "skey=<b>", "\u{202e}"] {
        assert!(!text.contains(harm), "{harm}");
    }
    let said = text.split("They call it:</p><blockquote>").nth(1).unwrap();
    let said = said.split("</blockquote>").next().unwrap();
    assert!(said.starts_with("&lt;/blockquote&gt;&lt;script&gt;alert(1)&lt;/script&gt;xxx"));
    assert!(said.ends_with("x\u{2026}"), "{said}");
    let line = text
        .split("<li>Every net.example.album space ")
        .nth(1)
        .unwrap();
    let line = line.split("</li>").next().unwrap();
    assert!(line.starts_with(&format!(
        "called &quot;{}\u{2026}&quot; you are in",
        "~".repeat(40)
    )));
    assert!(
        line.ends_with(
            "net.example.n006, net.example.n007 and 192 more); for those you keep yourself, see \
             their settings and who is in them"
        ),
        "{line}"
    );
    // The one with a key no space can have is not given, and is said not to
    // be.
    assert!(text.contains("<h3>Asked for, but not given"));
}

#[test]
fn an_account_whose_spaces_are_not_on_is_told_before_an_app_would_write_in_anothers() {
    let server = start("spaces-shut");
    let write = "atproto space:net.example.album?authority=*&collection=net.example.photo";
    let text = page(&server, write);
    let at = text.find(SHUT).unwrap();
    assert!(text[at..].contains("<code>solarpds spaces on</code>"));
    // It is beside the fields and the buttons, not above them all.
    assert!(at > text.find("id=\"password\"").unwrap());
    // Nothing is refused that these ask for.
    for scope in [
        "atproto".into(),
        write.replace("authority=*&", ""),
        write.replace("authority=*", &format!("authority={DID}")),
        write.replace("album?", "album?action=read&"),
        write.replace("album?", "album?action=delete&"),
    ] {
        let text = page(&server, &scope);
        assert!(!text.contains("Spaces are not switched on"), "{scope}");
    }
    // One that is switched off can write nothing at all, and is told that.
    server.store().deactivate(DID, now() * 1_000_000).unwrap();
    let text = page(&server, write);
    assert!(text.contains("This account is switched off on this server."));
    assert!(!text.contains("Spaces are not switched on"));
}

/// Switches an account's spaces on, as `solarpds spaces on` does: a key of its
/// own, and a document that names it.
fn switch_on(server: &Server, did: &str) {
    let store = server.store();
    let account = store.account(did).unwrap().unwrap();
    let secret = [did.as_bytes()[8]; 32];
    let key = SigningKey::from_bytes(Curve::P256, &secret).unwrap();
    let doc = store.did_doc(&account).unwrap().unwrap();
    let mut json = Vec::new();
    solarpds_drisl::to_json(&doc, &mut json).unwrap();
    let mut doc: Value = serde_json::from_slice(&json).unwrap();
    let methods = doc["verificationMethod"].as_array_mut().unwrap();
    methods.push(json!({
        "id": format!("{did}#atproto_kem"),
        "type": "Multikey",
        "controller": did,
        "publicKeyMultibase": key.public().to_multikey(),
    }));
    let doc = solarpds_drisl::from_json(doc.to_string().as_bytes()).unwrap();
    let mut bytes = Vec::new();
    assert!(doc.encode(&mut bytes));
    let handle = account.handle.as_deref();
    store.set_kem_key(&account, &secret).unwrap();
    assert!(!store.spaces_on(&account).unwrap());
    store
        .set_identity(did, handle, &bytes, now() * 1_000_000)
        .unwrap();
    assert!(store.spaces_on(&account).unwrap());
}

/// With the spaces on there is nothing to say of it, and what the app asks for
/// is said as ever. The server that was running when they were switched on goes
/// by it from then on.
#[test]
fn an_account_whose_spaces_are_on_is_told_nothing_of_it() {
    let server = start("spaces-on");
    let write = "atproto space:net.example.album?authority=*&collection=net.example.photo";
    assert!(page(&server, write).contains(SHUT));
    switch_on(&server, DID);
    let text = page(&server, write);
    assert!(!text.contains("Spaces are not switched on"), "{text}");
    assert!(!text.contains("solarpds spaces on"), "{text}");
    assert!(
        text.contains("<li>Every net.example.album space "),
        "{text}"
    );
}

/// Where the page could be anyone's it speaks of spaces that are not on as long
/// as one account that can sign in has them off, and no longer.
#[test]
fn where_all_accounts_have_their_spaces_on_nothing_is_said_of_it() {
    let server = start("spaces-all-on");
    let (second, third) = (
        "did:plc:zzzzzzzzzzzzzzzzzzzzzzzz",
        "did:plc:yyyyyyyyyyyyyyyyyyyyyyyy",
    );
    add_account(&server.store(), second, "other.test");
    add_account(&server.store(), third, "third.test");
    let write = "atproto space:net.example.album?authority=*&collection=net.example.photo";
    let general = "Spaces are not switched on yet for every account on this server.";
    assert!(page(&server, write).contains(general));
    switch_on(&server, DID);
    switch_on(&server, second);
    assert!(page(&server, write).contains(general));
    // Nobody signs in as one that is switched off.
    let at = now() * 1_000_000;
    server.store().deactivate(third, at).unwrap();
    assert!(!page(&server, write).contains("Spaces are not switched on"));
    server.store().activate(third, at).unwrap();
    assert!(page(&server, write).contains(general));
    switch_on(&server, third);
    let text = page(&server, write);
    assert!(!text.contains("Spaces are not switched on"), "{text}");
    assert!(
        text.contains("<li>Every net.example.album space "),
        "{text}"
    );
}

#[test]
fn where_it_could_be_anyones_the_page_speaks_of_everyones_spaces() {
    let server = start("spaces-two");
    let scope = format!("atproto space:net.example.album?authority={DID}&collection=*");
    // The only account there is can only be the one that signs in.
    let alone = page(&server, &scope);
    assert!(
        alone.contains("<li>Your own net.example.album spaces: "),
        "{alone}"
    );
    assert!(!alone.contains("Spaces are not switched on"));
    let store = server.store();
    add_account(&store, "did:plc:zzzzzzzzzzzzzzzzzzzzzzzz", "other.test");
    let text = page(&server, &scope);
    let theirs = format!("<li>The net.example.album spaces kept by {DID}: ");
    assert!(text.contains(&theirs), "{text}");
    assert!(text.contains("Spaces are not switched on yet for every account on this server."));
    // An app that asks for one account by name has its own said to be so.
    let hint = [("login_hint", HANDLE)];
    let app = app(&server, &scope);
    let text = open(&server, &pushed(&server, &app, &scope, &hint)).text();
    assert!(text.contains("<li>Your own net.example.album spaces: "));
}

#[test]
fn the_list_of_apps_says_which_reach_into_spaces_and_not_which_only_asked() {
    let server = start("spaces-apps");
    let list = |server: &Server| {
        let fields = [("handle", HANDLE), ("password", server.password.as_str())];
        request(server, "POST", "/account/apps", FORM, &form(&fields)).text()
    };
    stranger().sign_in(&server, "atproto space:net.example.album?action=create");
    assert!(!list(&server).contains("spaces</li>"));
    stranger().sign_in(
        &server,
        &format!("atproto space:net.example.album?authority={DID}&action=read"),
    );
    let text = list(&server);
    assert!(text.contains("<li>Reach your own spaces</li>"), "{text}");
    assert!(!text.contains("gives nothing"));
}

#[test]
fn a_set_can_give_spaces_and_the_page_says_so_under_its_name() {
    let server = start("spaces-set");
    let mut publisher = publish_type(&server, ALBUM, "Albums", json!(["net.example.photo"]));
    let nsid = "net.example.authFull";
    publisher.publish(
        nsid,
        json!([
            {"type": "permission", "resource": "space", "spaceType": ALBUM, "manage": ["create"]},
            repo(&["net.example.profile"]),
        ]),
    );
    put(&server, &publisher, nsid);
    let text = page(&server, &format!("atproto include:{nsid}"));
    let set = text.split("<section class=\"set\">").nth(1).unwrap();
    assert!(set.starts_with("<h3><code>net.example.authFull</code></h3>"));
    assert!(
        set.contains(
            "<h4>Reach your own spaces</h4><ul><li>Your own net.example.album spaces: read \
             everything their members put there; create, change and delete your own records \
             there (net.example.photo); make new ones; see their settings and who is in \
             them</li></ul>"
        ),
        "{set}"
    );
}

/// The answer to an app that asks for a token to call `lxm` elsewhere.
fn token_for(server: &Server, app: &Client, access: &str, lxm: &str) -> Reply {
    let nsid = "com.atproto.server.getServiceAuth";
    let nsid = format!("{nsid}?aud=did:web:pds.example.com%23atproto_pds&lxm={lxm}");
    app.call(server, access, "GET", &nsid, "", "")
}

#[test]
fn a_session_from_before_there_were_spaces_gets_no_token_for_them_elsewhere() {
    let server = start("spaces-tokens");
    let (app, other, third) = (stranger(), stranger(), stranger());
    let old = app.sign_in(
        &server,
        "atproto transition:generic transition:chat.bsky transition:email repo:* blob:*/*",
    );
    let named = other.sign_in(&server, "atproto rpc:com.atproto.space.getRecord?aud=*");
    let every = third.sign_in(
        &server,
        "atproto rpc:*?aud=did:web:pds.example.com%23atproto_pds",
    );
    for lxm in [
        "com.atproto.space.getRecord",
        "com.atproto.memberspace.getMembers",
        "com.atproto.managedspace.checkAccess",
        "com.atproto.personalspace.createSpace",
        "com.atproto.Space.createRecord",
    ] {
        let refused = token_for(&server, &app, &old.access, lxm);
        assert_eq!(refused.error(), (403, "ScopeMissingError".into()), "{lxm}");
        assert_eq!(
            token_for(&server, &third, &every.access, lxm).status,
            200,
            "{lxm}"
        );
        let named = token_for(&server, &other, &named.access, lxm).status;
        let want = if lxm == "com.atproto.space.getRecord" {
            200
        } else {
            403
        };
        assert_eq!(named, want, "{lxm}");
    }
    // What one server tells another is for no app to say, whatever it has.
    for lxm in [
        "com.atproto.space.notifyRepoUpdate",
        "com.atproto.space.notifyCredentialsRevoked",
        "com.atproto.space.notifySpaceUpdate",
        "COM.ATPROTO.SPACE.NOTIFYREPOUPDATE",
    ] {
        let refused = token_for(&server, &third, &every.access, lxm);
        assert_eq!(refused.error(), (400, "InvalidRequest".into()), "{lxm}");
    }
}

# test vectors for OAuth

What the reference implementation answers, kept here so that the tests run
without it. The tests in `crates/oauth/tests` read these files, hold this
server to every answer in them, and list by name each case where it answers
otherwise, with the reason. `tools/check-vectors.py` does not look at this
folder. It looks at the official test files, of which there are none for OAuth,
and at those in `tests/vectors/spaces`.

All keys and tokens here were made for these files and have never been used
for anything else. The private keys in `dpop.json`, and the one in
`assertions.json` (as a key a client should not have published), are for
tests only.

## scopes and permission sets

- `scopes.json`: 285 scopes with whether each is valid and its normal form, 13
  lists in normal form, 253 questions about what a list allows with the scope a
  refusal would name, and 43 small permission sets with the scopes each stands
  for. The questions are made up. The answers are those of
  [`@atproto/oauth-scopes`](https://www.npmjs.com/package/@atproto/oauth-scopes)
  0.6.0, written by `tests/oracles/reference-pds/scope-vectors.mjs`.
- `permission-sets/*.json`: 18 permission sets as eight publishers have them,
  each with its address, its CID and the record. They were read from the
  publishers' own repositories on 22 December 2026 and are unmodified, which the
  test checks by the CID. They are their publishers' work, not this project's.
- `permission-sets/_expected-expansions.json`: the scopes each of those stands
  for, by the same version of the same library and written by the same script.
- `simcluster-scope.txt`: the list of scopes one real app, simcluster.net, asks
  for at each sign-in, from its source on 22 December 2026.

There are many more cases of `space` scopes in `tests/vectors/spaces`.

To make the answers again, in `tests/oracles/reference-pds`:

```sh
npm ci && node scope-vectors.mjs
```

That leaves these files as they are unless the library has changed. The
permission sets and `simcluster-scope.txt` are copies, and no script here fetches
them again.

## proofs and assertions

- `dpop.json`: 40 DPoP proofs, thumbprints of keys on every curve, the example
  of RFC 9449, and the nonces for six times of day. Made on 22 December 2026
  with a script that is not kept here: it signed each proof with Node's own
  `crypto` and wrote down what `DpopManager.checkProof` of
  `@atproto/oauth-provider` 0.28.1 (with `jose` 5.10.0) answered, with the clock
  fixed at `now_ms`. That version is the one inside `@atproto/pds` 0.6.1. Its
  `www_authenticate_on_resource_server` texts are the reference's, and list
  algorithms this server does not take. The proof, the key and the access token
  in `rfc9449` are the RFC's own; their thumbprint and `ath` were checked with
  `jose` and SHA-256.
- `proofs.json`: 104 more proofs: several faults at once, to show which is named
  first, every way of writing `htu` that seemed worth trying, and odd forms of
  the header, the key and the token. Judged by `@atproto/oauth-provider` 0.30.1.
- `assertions.json`: client assertions, judged by the same version's
  `Client.authenticate`, with the key sets they were judged against. `jkt` is
  the SHA-256 thumbprint, which the script works out with `jose`; the reference
  keeps a SHA-512 one of its own here.
- `make-proofs.mjs`: `node make-proofs.mjs <folder with node_modules>` makes the
  last two files. The keys are new at each run, so the bytes change and the
  answers do not.

Where this server answers otherwise:

- The times in a proof are not held against a clock. The nonce says how old it
  is, and a board's clock can be wrong.
- A proof with an old nonce is told so before its key and its signature are
  looked at. The reference checks the signature first.
- Only ES256 is taken, a proof's `jti` has at most 256 bytes, and JSON,
  base64url and `htu` have to be written plainly.
- A client's clock may be half a minute ahead when it makes an assertion, and
  its key may be marked for signing as well as for checking.

## clients

`clients.json`: what `@atproto/oauth-provider` 0.28.1 and `@atproto/oauth-types`
0.8.1, the versions inside `@atproto/pds` 0.6.1, say of clients and what they
ask for.
Made on 22 December 2026 by `tests/oracles/reference-pds/client-vectors.mjs`,
which has every question in it:

```sh
cd tests/oracles/reference-pds && npm ci && node client-vectors.mjs
```

Nothing is fetched to make it. Where the reference would fetch a client's
document or its keys, it is handed them. Since 23 December 2026 `reference-pds`
has `@atproto/pds` 0.7.3, with `@atproto/oauth-provider` 0.31.0 and
`@atproto/oauth-types` 0.9.1, so those are what the script asks. The file kept
here is still the first one.

| section | what is asked | cases |
| --- | --- | --- |
| `client_ids` | whether an id is one, and the host or the whole client it names | 130 |
| `redirect_uris` | whether a web client and a native one may list it, each alone in a document | 86 |
| `redirect_matches` | whether an answer may go to one URI when another is registered | 46 |
| `documents` | whether a client's document is good, and what the server keeps of it | 131 |
| `real_documents` | the same, of documents in use | 1 |
| `requests` | whether an authorization request is good, for a given client | 61 |
| `answers` | the address a browser is sent to with an answer | 18 |

A case in `documents` or `requests` is one of the `bases`, or the `request`,
with the members in `set` put in and those in `drop` taken out. `ok` is what
came of it, `error` the code it was refused with and `says` the reference's
own words. Codes are those the endpoint answers with, which has fewer than
the checks behind it.

The later versions, 0.30.1 and 0.31.0 with 0.9.1, give the same answers but for
one: they say `invalid_request` for `response_type=token`, not
`unsupported_response_type`.

The public key in it was made for this file. Its private half was not kept.

`crates/oauth/tests/clients.rs` holds this server to all of it, and lists by
name every case where ours answers otherwise, with the reason.

`simcluster-client-metadata.json`: the client document of simcluster.net, a site
that signs people in with atproto and asks for more scopes than most. It was
made from the site's own source on 22 December 2026, not fetched from its
address.

# test vectors for spaces

What the reference implementation makes of the formats that atproto's spaces
use on the wire (the [permissioned data
proposal](https://github.com/bluesky-social/proposals/tree/main/0016-permissioned-data)),
kept here so that the tests run without it. The tests in `crates/space`,
`crates/syntax`, `crates/lexicon`, `crates/repo` and `crates/http` read these
files, hold this server to every answer in them, and list by name each case
where it answers otherwise, with the reason. `tools/check-vectors.py` checks
that each file is named in a test.

Made on 23 December 2026 with the packages the reference PDS 0.7.3 is made of,
all under MIT or Apache-2.0: `@atproto/space` 0.1.3, `@atproto/star` 0.1.2,
`@atproto/crypto` 0.5.9, `@atproto/syntax` 0.8.0, `@atproto/lex-cbor` and
`@atproto/lex-data` 0.1.13, `structured-headers` 1.0.1 and `jose` 5.10.0. The
policies are the reference PDS's own to judge, `@atproto/pds` 0.7.3. The answers
are theirs. The questions were made up for these files, but for the ones named
below.

Every key here is one byte written 32 times, was made for these files and is for
tests only. The clock was fixed at 1798000000, which is 04:26:40 UTC on that day.
The DIDs are made up, but for the authority's, which is an example in atproto's
own documentation.

| file | what is asked | cases |
| --- | --- | --- |
| `keys.json` | nothing: the keys, names and time that the others use | |
| `lthash.json` | what an element expands to, and the set hash after some are put in and taken out | 29 |
| `kem.json` | each step of agreeing on a MAC's key, and which key shares are refused | 29 |
| `structured-fields.json` | how a dictionary is read, and its normal form | 109 |
| `mac.json` | which `Accept-Signature` asks for a MAC, the answers, and what a syncer accepts | 76 |
| `credential-signature.json` | whether a request with a credential is signed as it must be | 86 |
| `tokens.json` | whether a delegation token, a credential or an attestation is good | 198 |
| `policies.json` | what is kept of a policy, who may do what under it, and how it, its members and all of a space's state are written | 238 |
| `star.json` | whether an archive is good: its framing alone, a repo's, a space's | 159 |
| `uris.json` | whether a name of a space, of a record in one, or a part of one is good | 130 |
| `http-joining.json` | what Node makes of a header given on several lines | 12 |

`accepted` is what came of it, and `error`, `code` and `message` are the
reference's own. An input too long to write out has its start and its length, and
its name says what it is made of.

`client-attestation.mjs` makes the vectors for an app's attestation, and
`scopes.json` is about OAuth scopes for spaces. `crates/oauth/tests` reads both.

## to make them again

In this folder:

```sh
npm ci
for name in keys lthash kem mac structured-fields http-joining credential-signature tokens uris client-attestation; do node $name.mjs; done
node star.mjs <atproto>/packages/star/tests/interop
node policies.mjs <pds>
```

`<atproto>` is a copy of <https://github.com/bluesky-social/atproto>, and `<pds>`
the folder that `npm install @atproto/pds@0.7.3`, done somewhere else, makes at
`node_modules/@atproto/pds`. That leaves
the files as they are, to the byte, unless a package has changed. The token in
`credential.jwt` was made once and is kept, since each one made has a new `jti`.

## from elsewhere

- `blake3-official.json`: BLAKE3's own vectors,
  [`test_vectors.json`](https://github.com/BLAKE3-team/BLAKE3/blob/1.8.9/test_vectors/test_vectors.json)
  at release 1.8.9, unmodified. CC0-1.0 or Apache-2.0.
- `hpke-official.json`: one entry, unmodified, of the 128 in
  [`test-vectors.json`](https://github.com/cfrg/draft-irtf-cfrg-hpke/blob/master/test-vectors.json),
  which the authors of HPKE (RFC 9180) publish with it: base mode,
  DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, export only. That is the suite spaces
  use, with another `info`.
- The first 56 cases of `framing` in `star.json` are the fixtures of
  [microcosm.blue/star](https://tangled.org/microcosm.blue/star), MIT or
  Apache-2.0, as the reference's tests have them.
- `kem.json` has the same HPKE entry's keys as its second case, with the `info`
  that spaces use, from the reference's tests.

## where this server answers otherwise

Each test names its cases. In short:

- What atproto's data model does not have is refused, and so is a record that is
  not written in its one way. The reference's reader lets floats, `undefined`,
  text that is not UTF-8, keys out of order and any nesting through, and its PDS
  then refuses most of them. Nesting over 32 deep is refused here alone.
- The name of a space has no fragment, and a path does not start with a byte
  order mark.
- A digest in an archive is 32 bytes long, and a member is there under the key
  that the reference itself writes, and no other.
- Tokens are read as JSON in atproto's data model: whole numbers, no claim twice,
  base64url without padding. A delegation token may live for ten minutes and no
  longer, and may not be from the future.
- A managing app at a `did:web` has to be at a host name that a handle could be,
  or on this machine. The apps a policy lists have a limit, all together, so that
  every policy fits an archive that is read back here.
- Structured fields follow RFC 9651 where the library does not: `1.0` stays
  `1.0`, and byte strings are written with padding.

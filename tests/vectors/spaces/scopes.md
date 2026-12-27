# scopes.json and client-attestation.json

What the reference implementation makes of the scopes an app asks for to get
into spaces, and of the token by which an app shows who it is. The tests in
`crates/oauth/tests` read both, hold this server to every answer in them, and
list by name each case where it answers otherwise, with the reason.

Made on 23 December 2026. The questions were made up for these files, but for
the scopes that real apps ask for, which are named as theirs in the script. The
answers are the reference's.

- `scopes.json`: which of 251 texts is a `space:` scope and its normal form, what
  a type's declared collections make of 16, which of 26 things 41 lists of
  scopes let an app do and the scope a refusal names for each, and what 36
  permission sets come to. By `@atproto/oauth-scopes` 0.6.0, with
  `@atproto/syntax` 0.8.0 and `@atproto/did` 0.5.7, all MIT or Apache-2.0.
  `scopes.mjs` writes it: `node scopes.mjs <folder with node_modules>`.
- `client-attestation.json`: 32 attestations, each with the keys it was judged
  by and the time it was. By `parseSpaceToken` of `@atproto/space` 0.1.3 and then
  `jwtVerify` of `jose` 5.10.0 with the options the reference PDS 0.7.3 gives it.
  Whether one was used before is not asked. The keys are one byte written 32
  times, and are for tests only.

Where this server answers otherwise:

- Only a DID that an account can have can keep a space: a `did:plc` as the
  directory writes it, or a `did:web` that is a host name. The reference takes
  a DID of any kind.
- `space:a.b.c??action=read` is not a scope. The reference loses the second `?`.
- A `%` in a DID is written `%25` in the normal form, so that reading it again
  gives the same DID.
- A type's collections are written only into a scope that lets an app write, and
  `self` stays `self` in what an app is given.
- An attestation is taken for five seconds past its end, may live for ten
  minutes and no longer, and may not be from the future. It has to be signed with
  ES256, and its times are whole numbers.

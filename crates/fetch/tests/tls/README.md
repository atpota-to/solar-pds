# A certificate for the tests

`authority.der` is a certificate authority made up for these tests, and
`server.der` a certificate it signed for `*.example.com`, with its
private key in `server.key.der` (PKCS #8). Both are P-256 and good until
2126. Only this crate's unit tests trust the authority
(`src/stand_in.rs`): the program trusts Mozilla's roots and no others.
The private key is public by being here, and proves nothing to anyone
else. The authority's own key was thrown away once it had signed.

Made on 22 December 2026 with OpenSSL 3, by `make.sh` beside this file,
which makes all three afresh.

# trying it with the Bluesky app

Step 4 of the [build plan](build-plan.md) is done when a post with an
image, a video, a custom feed and a direct message all work from the
official app. That check needs a phone, a public host name and an account
in the PLC directory, none of which the work so far has had. These are the
steps for running it. **Nobody has run them end to end yet**: each command
is tested on its own, against stand-ins, as [server](server.md) and
[identity](identity.md) say, and the first real run will find what that
missed. Use a throwaway account.

## what it needs

- A machine the internet can reach on port 443, a Pi or anything else
  running Linux.
- A host name for it, say `pds.example.com`, with its DNS pointing there.
- [Caddy](https://caddyserver.com), or another proxy that gets a TLS
  certificate and passes requests on with an `X-Forwarded-For` header. The
  server speaks plain HTTP and expects to be reached only through one.
- `curl`, and `jq` for one step.
- The program, built for the machine: `cargo build --release`, or
  `tools/build-static.sh aarch64` for a Pi, which puts a single static file
  in `target/aarch64-unknown-linux-musl/release/solarpds`.

## the account

A `did:plc` is made by sending its first operation to the PLC directory,
and the operation names the key that may change the DID later and the key
the repo is signed with. To keep this short, one key does both here. The
reference PDS keeps them apart, and a real account should: whoever holds
this file can take the account over, and losing it loses the DID.

```sh
# A new secp256k1 key: 64 hexadecimal digits. Keep this file safe.
head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' > account.key
chmod 600 account.key

# The DID's first operation: the handle is the host name itself, which
# the server can vouch for without any DNS record of its own.
solarpds plc genesis account.key --handle pds.example.com \
  --pds https://pds.example.com > genesis.json
did="$(jq -r .did genesis.json)"
echo "$did"
```

Sending the operation makes the DID public, for good. The directory keeps
every DID's history; a mistake can be corrected by a later operation signed
with the same key, but not taken back.

```sh
curl -sS -X POST "https://plc.directory/$did" \
  -H 'content-type: application/json' --data "$(jq -c .operation genesis.json)"
```

Then the account, its document, as the directory now has it, and app
passwords: an ordinary one, and a privileged one, which direct messages
need.

```sh
solarpds create-account store.db "$did" --key account.key
curl -sS "https://plc.directory/$did/log" | solarpds plc check "$did" - > doc.json
solarpds identity store.db doc.json
solarpds app-password store.db "$did" create phone
solarpds app-password store.db "$did" create phone-messages --privileged
```

Each app password is printed once.

## the server

```sh
solarpds serve store.db --hostname pds.example.com --crawl bsky.network
```

It listens on `127.0.0.1:2583`. A Caddyfile for the proxy in front:

```text
pds.example.com {
	reverse_proxy 127.0.0.1:2583
}
```

Caddy passes WebSocket connections on as they are, which the firehose
needs, and writes `X-Forwarded-For`, which the firehose's limits for each
address use. `--crawl bsky.network` asks Bluesky's relay to read the
firehose once the server is listening; until a relay reads it, nothing
written here reaches the AppView, and the app shows posts made here only on
this server.

## the app

In the Bluesky app, sign in, choose a custom hosting provider and give
`https://pds.example.com`, then the handle, `pds.example.com`, and an app
password. With the privileged one, direct messages should work too.

What to try, in the order the build plan names them: a post with an image;
a video (the app hands it to Bluesky's video service, which uploads it here
with a token this server signed); a custom feed; a direct message. Then the
timeline, notifications and a profile edit.

## what is most likely to go wrong

- **The relay.** Nothing here has been read by a running relay, only by
  Bluesky's relay code run as a program. If posts do not reach the AppView,
  the relay may say why: try
  `curl "https://bsky.network/xrpc/com.atproto.sync.getRepoStatus?did=$did"`,
  though whether the relay answers that call has not been checked.
- **The AppView, the chat service and feed generators.** Each checks the
  service tokens this server signs by looking up the account's DID. The
  tokens pass the reference's own verifier; the real services have not
  seen one.
- **The clock.** Tokens and record keys come from the machine's clock. A
  Pi without a real-time clock must have the time set before the server
  starts.
- **Preferences.** The birth date is never shown to, or taken from, an app
  password's session, as in the reference, so the app may ask for it and
  fail to keep it.

Anything that goes wrong is worth writing down with the commands that led
to it. The server writes what it could not do to standard error.

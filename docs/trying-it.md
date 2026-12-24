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
- `jq`, for one step.
- The program, built for the machine: `cargo build --release`, which leaves
  it in `target/release/solarpds`, or `tools/build-static.sh aarch64` for a
  Pi, which puts a single static file in
  `target/aarch64-unknown-linux-musl/release/solarpds`. The commands below
  call it `solarpds`, so copy it to where the shell looks for programs.

## the account

`create-account` makes the account and its `did:plc` in one step. It signs
the DID's first operation with a rotation key the store keeps, names a new
key for the repo, and sends the operation to the PLC directory. Sending it
makes the DID public, for good: the directory keeps every DID's history,
and a mistake can be corrected by a later operation, not taken back.

Whoever holds the store can move the account anywhere. A recovery key of
your own, listed first, lets you take it back without the store. One way to
make one, kept somewhere other than the machine:

```sh
head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' > recovery.key
chmod 600 recovery.key
# Its public half, as a did:key: the first rotation key of a throwaway DID
# made only to print it, and sent nowhere.
recovery="$(solarpds plc genesis recovery.key --handle x.invalid --pds x.invalid \
  | jq -r '.operation.rotationKeys[0]')"
```

Then the account, with the handle the host name itself, which the server
can vouch for without any DNS record of its own, and app passwords: an
ordinary one, and a privileged one, which direct messages need.

```sh
solarpds create-account store.db --handle pds.example.com \
  --hostname pds.example.com --recovery-key "$recovery"
did="$(solarpds accounts store.db | awk '{print $1}')"
solarpds app-password store.db "$did" create phone
solarpds app-password store.db "$did" create phone-messages --privileged
```

Each app password is printed once. Without `--recovery-key` the store's key
is the only one. The store is then all there is to have the account by, so
[make a copy](power.md#making-a-copy) of it once the account is made, and keep
that somewhere safe as well.

## the server

```sh
solarpds serve store.db --hostname pds.example.com --crawl bsky.network
```

It listens on `127.0.0.1:2583` and has the terminal until it is stopped, so
the commands further down go in another one. A Caddyfile for the proxy in
front:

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

## an app that uses OAuth

Apps that ask only for a handle, atpota.to among them, send the browser to
this server to ask whether they may come in. That takes the account's own
password, which is not an app password:

```sh
did="$(solarpds accounts store.db | awk '{print $1}')"
solarpds password store.db "$did"
```

Give the app the handle. It should open a page at
`https://pds.example.com/oauth/authorize` that names the app and says what
it asks for; the password and Allow bring the browser back to the app.
`https://pds.example.com/account` lists the apps let in and signs them out.
[OAuth](oauth.md) says what is known to be missing.

If the app keeps things in [spaces](spaces.md), such as an album for a few or
a room for members, the same page says which and what it may do there. An
account made as above has what that takes. One from before this server had
spaces does not: `serve` says so when it starts, and
`solarpds spaces on store.db "$did"` sees to it. An app that somebody signed in
to before that has to be signed in to again. To see what is there afterwards:

```sh
solarpds spaces list store.db "$did"
```

## what is most likely to go wrong

- **OAuth.** No app on the internet has signed in here. The server has to
  fetch what the app says about itself, over TLS 1.3 only, and an app whose
  host speaks nothing newer than 1.2 cannot be let in.
- **Spaces.** No app that people use has kept anything in one here. Where
  others are in the space, this server and theirs have to reach each other over
  the internet, and that has been done only on one machine.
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

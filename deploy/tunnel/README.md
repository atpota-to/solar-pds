# The far end of a board's tunnel

A board that runs Solar PDS, such as the one in [firmware/esp32-c5](https://github.com/atpota-to/solar-pds/blob/main/docs/esp32-c5.md), stands
on a home network, where nobody outside can reach it. With the code in this folder it needs no other
machine at home for that. The board dials out to a small program of yours at Cloudflare and keeps
that connection open. Cloudflare holds the public name and its certificate, the program hands each
request to the board, and the answer goes back the same way.

The program is a Worker with one Durable Object, both in [far.js](far.js). It has run in `workerd`,
the program that Cloudflare runs Workers with, on a Linux computer. **Nothing in this folder has been
tried at Cloudflare itself.** The names of menus below come from Cloudflare's documentation, read on
1 January 2027, and may be called something else by now.

## who can read what goes through

Cloudflare can. HTTPS ends there, so every request lies open for a moment before it goes on to the
board: passwords at sign-in, session tokens, private messages that apps pass through the server, and
all that is posted. The same is true of Cloudflare Tunnel and of any other service that holds the
certificate for you. If that is not acceptable, this is the wrong way in.

Three others can get there too:

- whoever gets into your Cloudflare account,
- whoever can change the copy of this code that Cloudflare builds from, if it builds from one,
- whoever has the tunnel key, who can put a board of their own in the place of yours and be sent what
  was meant for it.

Turn on two-step sign-in for both accounts. The accounts' signing keys never go through the tunnel.
They are on the card, and whoever takes the card has them.

far.js writes no log, and wrangler.jsonc switches Cloudflare's log of the Worker off. Cloudflare's
own statistics of a domain are not touched by that.

## setting it up

This is for a server that is new, with a name that nothing uses yet. If the name is in use, read
[moving from a tunnel that is in use](#moving-from-a-tunnel-that-is-in-use) first.

You need a domain whose DNS is at Cloudflare, and an account at GitHub or GitLab. Both may be free
ones. `pds.example.com` stands for the name you want.

1. **Make a key.** Let your password manager make a password of 40 letters and digits, and keep it
   there. Shorter than 32 is refused.

2. **Put the far end at Cloudflare.** This button copies the folder into a new repository in your
   GitHub or GitLab account, asks for the key as `TUNNEL_KEY`, and deploys it:

   [![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/atpota-to/solar-pds/tree/main/deploy/tunnel)

   It works only while the repository it points to is public. If you would rather not have a second
   repository, there are [two other ways](#without-a-second-repository).

3. **Give it the name.** At Cloudflare: Workers & Pages, then `solarpds-tunnel`, Settings, Domains &
   Routes, Add, Custom Domain. Newer pages may have a tab Domains with Add Domain instead. Enter
   `pds.example.com`. Cloudflare makes the DNS record and the certificate. Each handle below that
   name, such as `alice.pds.example.com`, has to be added in the same way, since a star is not
   possible there. The server's own name must not begin with `tunnel.`, which is kept for boards.

4. **Look.** In a browser, `https://pds.example.com` now says "This server is not connected at the
   moment". That is right: no board is there yet. If it says `NoKey`, the key did not arrive.

5. **Tell the board.** With the card in a computer, `solarpds.txt` needs two lines:

   ```
   hostname = pds.example.com
   tunnel_key = the 40 letters and digits
   ```

   Do this after step 3. A name that was looked up before it existed may be remembered as missing for
   a while.

6. **Look again**, on a phone with its Wi-Fi off: `https://pds.example.com/xrpc/_health` shows a
   version.

Two settings of the domain matter. Bot Fight Mode should be off, since it may stop apps and other
servers, which are programs and not browsers. TLS 1.3 has to be on, which it is unless somebody
switched it off (SSL/TLS, Edge Certificates), because the board speaks nothing older.

## without a second repository

**From a repository you already have.** If you have a copy of solar-pds in your own account,
Cloudflare can build from that: Workers & Pages, Create application, then GitHub or GitLab, and choose
it. The name has to be `solarpds-tunnel`, as in wrangler.jsonc, and the path, under the advanced
settings, `deploy/tunnel`. The deploy command that is filled in, `npx wrangler deploy`, can stay. The
Worker is not asked for a key this way. Add it afterwards: the Worker's Settings, Variables and
Secrets, Add, of the type Secret, with the name `TUNNEL_KEY`. Cloudflare builds again at each push to
that repository, whatever it changed, unless you narrow the watch paths to this folder.

**From a computer**, with Node.js and no repository at Cloudflare at all:

```sh
cd deploy/tunnel
npx wrangler login
npx wrangler deploy
npx wrangler secret put TUNNEL_KEY
```

The third command puts the far end there without a key, and until the fourth it answers everybody
with `NoKey`. Nobody else's push can change it then, and it gets no updates until you deploy again.

Then go on with step 3 above.

## moving from a tunnel that is in use

Here the public name already leads to another machine, and should be away for as short a time as
possible. A second name lets you see that the board is connected before you touch the first.

1. Do steps 1 and 2 above.
2. In step 3, add `tunnel.example.com` and not the public name. It has to begin with `tunnel.`. Only a
   board is answered there, and everybody else is told so.
3. On the card, `hostname` stays the public name, and there is one line more:

   ```
   hostname = pds.example.com
   tunnel = tunnel.example.com
   tunnel_key = the 40 letters and digits
   ```

4. Start the board and wait until its screen says that it is connected. Nothing has changed for
   anybody yet.
5. Now the public name, which is away from here to the end of this step. In Cloudflare's DNS page,
   under Records, delete the old record of `pds.example.com`: a Custom Domain cannot be added where a
   CNAME is. Then add `pds.example.com` to the Worker, and each handle below it.
6. Look at `https://pds.example.com/xrpc/_health` from outside. Once that works, switch the old tunnel
   off.

The accounts must be on one machine only. If the board has a copy of the store that the old machine
still serves and writes to, the two write two different histories, and the tunnel does not prevent
that. [moving.md](https://github.com/atpota-to/solar-pds/blob/main/docs/moving.md) is about that part.

`tunnel.example.com` can stay as it is afterwards.

## if it does not work

| what a browser shows at the public name | what it means |
| --- | --- |
| `NoKey` | `TUNNEL_KEY` is missing at Cloudflare, or shorter than 32 characters |
| This server is not connected at the moment | the far end is right, and no board is connected: it is starting, has no internet, or has another key |
| The server is busy; Too many requests at once | the board is connected and has no room just now; try again in a few seconds |
| The server went away before it had answered | the connection broke in between. What was asked may have been done, so look before you post it again |
| Only a board is answered here | that is the board's own name, and as it should be |
| Error 1027 | the 100,000 requests of a day are used up; it goes on at midnight UTC |

What the board is told when it knocks: 403 if the keys differ, 503 if there is no key at the far end,
409 if it was replaced and the other board is still there. In the last case, if you have only one
board, somebody else has your key. Change it. What the screen makes of each is in
[esp32-c5.md](https://github.com/atpota-to/solar-pds/blob/main/docs/esp32-c5.md).

A Wi-Fi network that wants a login page first does not work, since the board cannot fill one in.

## another key

Worker, Settings, Variables and Secrets: put in the new one and deploy. Write the same into
`solarpds.txt`. Then open the public name once in a browser. The first request after the change
throws out whoever is connected with the old key. Until one comes, such a board stays connected but
is sent nothing.

## the card is lost, or somebody had it

In this order:

1. Delete the secret `TUNNEL_KEY` at Cloudflare. That stops the server for everybody, a stranger's
   board included.
2. On a computer, with a copy of the store, `solarpds plc change <store> --new-keys` and then the same
   with `--send`. Until that is done, whoever has the card can act as you, and may be quicker. What the
   two do is in [identity.md](https://github.com/atpota-to/solar-pds/blob/main/docs/identity.md).
3. A new password for each account, and new app passwords.
4. A new tunnel key at both ends, and a new password for the Wi-Fi network, which was on the card too.

## without a domain

In your own copy, change `"workers_dev": false` in wrangler.jsonc to `true`. After the next deploy
Cloudflare shows a name that ends in `workers.dev`. That is then the `hostname`, and there is no
`tunnel`. Handles below it are not possible. The accounts' identities name the server, so changing to
a domain of your own later is a move and more than a setting.

## limits

- The free plan has 100,000 requests a day for Workers and as many for Durable Objects. One request to
  the server is one of each, and every 20 messages that the board sends count as one more of the
  second, which makes 6 to 10 for 1 MB of pictures (reckoned). Anybody can use them up by asking often
  enough, and then the server is away until midnight UTC.
- Cloudflare takes uploads of up to 100 MB on the free plan.
- The board has places for six requests at once, four of them for one address, and for five readers of
  its events. Who finds no place waits for up to 10 seconds. A client that holds up its own request
  loses its place to one that waits.
- When Cloudflare restarts the object, which it does as it likes, whatever is under way breaks off and
  the board dials again. Events that readers had not yet got come with their cursor.
- A request whose client has gone may still be carried out, if the client only closed the connection
  while it waited for a place.
- The free plan's limit of computing time is 10 ms for a request to a Worker. For a Durable Object one
  page says 30 seconds for each message, and another gives the same limits as for Workers. The
  work for each message is [far below either](#the-tests). If Cloudflare should count a whole answer as
  one, pictures of more than about 1 MB and large exports could break off, which a client would see.
- Cloudflare places the object near whoever asks first, and it stays there. If that was a bot on
  another continent, each request takes the longer way. Nothing else suffers.
- Certificates are public, so strangers will find the names.

## the frames

Both ends are written from this. The board's is in the firmware.

### the upgrade

```
GET /.tunnel/1 HTTP/1.1
Host: pds.example.com
Connection: Upgrade
Upgrade: websocket
Sec-WebSocket-Version: 13
Sec-WebSocket-Key: <16 random bytes, base64>
Authorization: Bearer <key>
User-Agent: solarpds
x-tunnel-streams: 6        1 to 64, ordinary requests at once
x-tunnel-readers: 5        1 to 64, WebSocket readers at once
x-tunnel-window: 16384     what the board can hold of each stream, at least 16384
x-tunnel-yield: 1          only if it does not want to replace another board
```

It is answered with 101, `x-tunnel-window: 65536` and `x-tunnel-time: <ms since 1970>`, or with 403
WrongKey, 404 another version, 409 Taken, 426 no upgrade or 503 NoKey, each with JSON
`{"error","message"}`.

### binary messages

Each is one frame of 4 to 16,388 bytes: the type, a flag or reason, the stream's number in two bytes,
big-endian, from 1 to 65,535, and what it carries.

| type | name | from | second byte | carries |
| --- | --- | --- | --- | --- |
| 2 | OPEN | far end | 1 for a WebSocket reader, else 0 | the whole head of the request, at most 16,384 bytes |
| 3 | DATA | both | 0 | 1 to 16,384 bytes; the board sends at most 8,192 |
| 4 | END | board | 0 | nothing: the server has closed, the answer is complete |
| 5 | RESET | both | the reason | nothing |
| 6 | CREDIT | both | 0 | four bytes, big-endian: how many more bytes may be sent |

The reasons: 0 done or no longer wanted, 1 refused and nothing reached the server, 2 cut, 3 a rule was
broken.

**Streams.** The far end gives the numbers. It counts from 1 in each session, leaves out those in use,
and goes from 65,535 back to 1. An upload has no END, because its head says how long it is or that it
comes in chunks. The far end sends RESET 0 when it has the whole answer, when the client has gone, when
the answer came before the upload was done, and when the place goes to somebody else.

**Flow.** To the board 16,384 bytes of each stream may be on their way, and what an OPEN carries counts
as well. To the far end it is 65,536. Credit is given only for bytes that were passed on, once a
quarter of the window is owed. For readers the far end gives it at once. Only DATA waits for credit.

**Errors of one stream.** DATA beyond the window, credit above 2^31-1 in all, or an OPEN for a number in
use: RESET 3. An OPEN beyond the number agreed, or a server that is not reached within a second: RESET 1. DATA
for a number that is not known: the far end answers RESET 0, the board ignores it. Both ignore END, RESET
and CREDIT for such a number, since they cross on the way.

**Errors that end the session**, with the close code 1002: a message too short or too long, a type that
is not known, the number 0, a CREDIT without exactly four bytes, and OPEN or END from the wrong end.

### text messages and close codes

`ping` from the board every 25 s is answered with `pong`, and `time` with `time <ms since 1970>`. The
board gives up after 60 s without anything, the far end after 75 s.

The board is closed with 1001 silent, 1002 a rule was broken, 4001 replaced or 4003 another key. Readers
are closed with 1001 come back with your cursor, or 1008 a reader only listens.

### what a client sees

| case | answer |
| --- | --- |
| no board | 503, Retry-After 30 |
| no place within 10 s, or RESET 1 | 503, Retry-After 5 |
| readers have not read what they were given | 503, Retry-After 60 |
| the board or the stream lost before the answer's head | 502 |
| lost after the head | a connection that breaks, never a clean end |
| a head over 16,384 bytes | 431 |
| a small body that is not whole in 30 s | 408 |

### frames as built

What the text above leaves open, and how far.js has it:

- A DATA with nothing in it is ignored, and so is anything that an END or a RESET carries. The far end
  sends neither.
- The far end sends DATA of an upload only once it has room for 4,096 bytes of it. A board that gives
  credit as above always gets there, because it never owes more than that for long.
- An answer has to have a length or come in chunks. One that only ends when the connection does could not
  be told from a cut one, and the client gets 502. The server writes none.
- An answer to HEAD, and one with the status 204, 205 or 304, is over with its head. RESET 0 follows.
- RESET 0 also goes out when the last byte of an answer is there and its END is not. The two then cross.
- Every message from the board is a sign of life, not just `ping`.
- No extension of WebSocket is agreed to, so nothing comes packed.
- After a Close the board should answer it and close the connection itself. workerd leaves it open for 10
  seconds more.
- `Host` is the name from the request's address, in small letters. Values of headers are UTF-8, in both
  directions.
- Each message for a reader has to be one WebSocket frame, unmasked, of at most 8 MB. Anything else is
  RESET 3. A reader gets 8 MB in one connection and is then closed with 1001.
- `x-tunnel-yield` counts only if it is exactly `1`.

## the tests

They need Linux, Node.js 22 or later, `unshare`, and workerd, which is 154 MB:

```sh
cd deploy/tunnel
npm install --no-save --no-package-lock workerd@1.20261229.1
npm test
```

Or set `WORKERD` to where the program is. Without it the tests fail and say so. They take about half a
minute and run in a network of their own that has only the loopback in it. Where making one is not
allowed to everybody, as on some versions of Ubuntu, they have to run as root.

A stand-in for the board notes whatever the far end does against the frames above. Behind it is a small
made-up server. The tests go through answers, uploads, cuts, forged headers, the key, places, slow
clients, readers and a sleep of the object.

What one message costs is measured too, as processor time of all of workerd, which is more than
Cloudflare counts:

| | processor time | messages |
| --- | --- | --- |
| a small request and its answer | 0.5 to 0.6 ms | 1 from the board, 2 to it |
| 8 KiB of an answer | 0.06 ms | 1 from the board, a credit for every second one |
| 1 MB picture to a client | 6 to 8 ms | about 125 from the board, 59 to it |
| 1 MB picture to the server | 7 to 8 ms | about 125 to the board |
| 5,000 bytes of news for a reader | 0.05 ms | 1 from the board, 1 credit |

These are from a shared virtual machine (Xeon, 2.3 GHz), not from Cloudflare. The test fails at 1 ms
for a frame and at 5 ms for a small request.

Cloudflare's own front, its limits and the steps above are not covered by any of this.

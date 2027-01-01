# The far end of a board's tunnel

A board that runs Solar PDS, such as the one in [firmware/esp32-c5](https://github.com/atpota-to/solar-pds/blob/main/docs/esp32-c5.md), stands
on a home network, where nobody outside can reach it. With the code in this folder it needs no other
machine at home for that. The board dials out to a small program of yours at Cloudflare and keeps
that connection open. Cloudflare holds the public name and its certificate, the program hands each
request to the board, and the answer goes back the same way.

**Cloudflare can read all of it, passwords included.** [More on that](#who-can-read-what-goes-through)
is below, and worth reading before you start.

This is one half. The other, which dials out, comes with the board's firmware. The program here, in
[far.js](far.js), has run on a Linux computer in `workerd`, which is what Cloudflare runs such programs
with, and a stand-in took the board's part. **It has not been tried at Cloudflare itself, nor with a
real board.** The names of menus below come from Cloudflare's documentation, read on 1 January 2027, and
may be called something else by now.

## setting it up

This is for a server that is new, with a name that nothing uses yet. If the name is in use, read
[moving from a tunnel that is in use](#moving-from-a-tunnel-that-is-in-use) first.

You need an account at GitHub or GitLab, one at Cloudflare, and a domain that Cloudflare does the DNS
for. Both accounts may be free ones. [Cloudflare's page](https://developers.cloudflare.com/fundamentals/manage-domains/add-site/)
says how a domain gets there. `pds.example.com` stands for the name you want.

1. **Make a key.** Let your password manager make a password of 40 letters and digits, and keep it
   there. Shorter than 32 is refused.

2. **Put the far end at Cloudflare.** This button copies the folder into a new repository in your
   GitHub or GitLab account, asks for the key as `TUNNEL_KEY`, and deploys it:

   [![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/atpota-to/solar-pds/tree/main/deploy/tunnel)

   The first time, GitHub asks whether Cloudflare may use your account. Access to the new repository
   alone is enough. The button works only while the repository it points to is public. If you would
   rather not have a second repository, there are [two other ways](#without-a-second-repository).

3. **Give it the name.** At Cloudflare: Workers & Pages, then `solarpds-tunnel`, Settings, Domains &
   Routes, Add, Custom Domain. Newer pages may have a tab Domains with Add Domain instead. Enter
   `pds.example.com`. Cloudflare makes the DNS record and the certificate. Each handle below that
   name, such as `alice.pds.example.com`, has to be added in the same way, since a star is not
   possible there. The server's own name must not begin with `tunnel.`, which is kept for boards.

4. **Let programs in.** Apps, other servers and the board itself are programs and not browsers, and
   Cloudflare turns some of those away. At Cloudflare choose the domain, then Security, Settings, and
   switch off both **Bot Fight Mode** and **Browser Integrity Check**. The second is on unless somebody
   changed it. Both count for the whole domain. If there is a website on it that needs them, a configuration rule can switch
   the check off for `pds.example.com` alone. TLS 1.3 has to be on, which it is unless somebody switched
   it off (SSL/TLS, Edge Certificates), because the board speaks nothing older.

5. **Look.** In a browser, `https://pds.example.com` says "This server is not connected at the moment".
   That is right: no board is there yet. If the browser complains about the certificate, it is not ready.
   For a domain that is new at Cloudflare that can take up to a day. If it says `NoKey`, put the key in:
   the Worker's Settings, Variables and Secrets, Add, of the type Secret, with the name `TUNNEL_KEY`, and
   then Deploy.

6. **Tell the board.** With the card in a computer, `solarpds.txt` needs two lines:

   ```
   hostname = pds.example.com
   tunnel_key = the 40 letters and digits
   ```

   Do this after step 3. A name that was looked up before it existed may be remembered as missing for
   a while.

7. **Look again**, on a phone with its Wi-Fi off: `https://pds.example.com/xrpc/_health` shows a
   version.

## if it does not work

| what a browser shows at the public name | what it means |
| --- | --- |
| a warning about the certificate | it is not ready yet. Wait, for a new domain up to a day |
| `NoKey` | `TUNNEL_KEY` is missing at Cloudflare, or shorter than 32 characters |
| This server is not connected at the moment | the far end is right, and no board is connected: it is starting, has no internet, or has another key |
| The server is busy; Too many requests at once | the board is connected and has no room just now; try again in a few seconds |
| The server went away before it had answered | the connection broke in between. What was asked may have been done, so look before you post it again |
| Cloudflare broke this off, or the free requests of the day are used up | once: Cloudflare restarted the program, so look as above. Every time: the day's requests are probably gone, and it goes on at midnight UTC |
| The key is being changed | the new key has not got everywhere at Cloudflare yet; try again in a minute |
| Only a board is answered here | that is the board's own name, and as it should be |
| Error 1010, or a page that wants to check your browser | step 4 is not done. It may show only in apps, and only in some of them |
| Error 1027 | the 100,000 requests of a day are used up; it goes on at midnight UTC |

What the board is told when it knocks:

- 403: the keys differ.
- 404: it speaks a newer version than the far end, which then needs [an update](#a-newer-version).
- 409: it was replaced, and the other board is still there. If you have only one board, somebody else has
  your key. Change it.
- 503: there is no key at the far end, or Cloudflare has trouble or the day's requests are used up.
  `NoKey` or `ServiceUnavailable` in the answer tells which.

What the screen makes of each is in
[esp32-c5.md](https://github.com/atpota-to/solar-pds/blob/main/docs/esp32-c5.md).

A Wi-Fi network that wants a login page first does not work, since the board cannot fill one in.

## the card is lost, or somebody had it

Whoever has the card has the tunnel key and the accounts' signing keys. In this order:

1. **Stop the tunnel.** At Cloudflare, in the Worker's Settings, Variables and Secrets, delete
   `TUNNEL_KEY` and press Deploy. Nothing changes before Deploy. Then open the public name in a browser,
   again and again until it says `NoKey`. That request cuts off whichever board is connected and the
   apps and relays that follow it. From then on the server is stopped for everybody. If nobody asks for
   anything, the far end finds out by itself before it passes the next event on, or after about five
   minutes if it is busy all the time.
2. **New signing keys.** On a computer, with a copy of the store, `solarpds plc change <store> --new-keys`
   and then the same with `--send`. Step 1 stops only this way in. Until the second command has gone
   through, whoever has the card can act as you from anywhere, and may be quicker. What the two do is in
   [identity.md](https://github.com/atpota-to/solar-pds/blob/main/docs/identity.md).
3. A new password for each account, and new app passwords.
4. A new tunnel key at both ends, and a new password for the Wi-Fi network, which was on the card too.

## another key

Worker, Settings, Variables and Secrets: put in the new one and press Deploy. Write the same into
`solarpds.txt`. Then open the public name once. As above, the first request that comes by way of the new
key throws out whoever is connected with the old one. It may take some minutes until all of Cloudflare
has the change. Until then a request here and there says "The key is being changed", and a board may be
refused once or twice.

## a newer version

The button made a copy, and nothing that changes here gets there by itself. To update, open `far.js` in
your copy at GitHub or GitLab, put the new text in its place and commit. Do the same with `wrangler.jsonc`
if the notes of the version say so, and keep what you changed in it. Cloudflare builds and deploys that.
If you came one of the [other ways](#without-a-second-repository), sync your copy or deploy again. The key
and the names stay. The board may be cut off once and dials again.

## taking it down

Accounts that live on the server have to
[move](https://github.com/atpota-to/solar-pds/blob/main/docs/moving.md) first. Then, in this order: take
the names off the Worker (Settings, Domains & Routes), delete the Worker, delete the repository, and at
GitHub, under Settings, Applications, take away the access of "Cloudflare Workers and Pages". A
repository that is deleted alone leaves the Worker running. Cloudflare keeps the certificates of the
names until you delete them under SSL/TLS, Edge Certificates, but they do no harm. Not tried.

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

## without a second repository

**From a repository you already have.** If you have a copy of solar-pds in your own account,
Cloudflare can build from that: Workers & Pages, Create application, then GitHub or GitLab, and choose
it. The name has to be `solarpds-tunnel`, as in wrangler.jsonc, and the path, under the advanced
settings, `deploy/tunnel`. The deploy command that is filled in, `npx wrangler deploy`, can stay. The
Worker is not asked for a key this way, so put it in as step 5 above says. Cloudflare builds again at each
push to that repository, whatever it changed, unless you narrow the watch paths to this folder.

**From a computer**, with Node.js and no repository at Cloudflare at all:

```sh
cd deploy/tunnel
npx wrangler login
npx wrangler deploy
npx wrangler secret put TUNNEL_KEY
```

The third command puts the far end there without a key, and until the fourth it answers everybody
with `NoKey`. Nobody else's push can change it then.

Then go on with step 3 above.

## moving from a tunnel that is in use

Here the public name already leads to another machine, and should be away for as short a time as
possible. A second name lets you see that the board is connected before you touch the first.

1. Do steps 1, 2 and 4 above.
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
5. In Cloudflare's DNS page, under Records, write down the type, the name and the target of the record of
   `pds.example.com`, and of each handle below it that has a record of its own. That is the way back.
6. Now the public name, which is away from here to the end of this step. Delete those records: a Custom
   Domain cannot be added where a CNAME is. Then add `pds.example.com` to the Worker, and each handle
   below it. A record for `*.pds.example.com` can stay until all handles are added.
7. Look at `https://pds.example.com/xrpc/_health` from outside. Once that works, switch the old tunnel
   off.

If it does not work and you want to go back: take `pds.example.com` and the handles off the Worker first,
and then make the old records again as you wrote them down. Leave the old machine running until you are
sure. None of this has been tried.

The accounts must be on one machine only. If the board has a copy of the store that the old machine
still serves and writes to, the two write two different histories, and the tunnel does not prevent
that. [moving.md](https://github.com/atpota-to/solar-pds/blob/main/docs/moving.md) is about that part.

`tunnel.example.com` can stay as it is afterwards.

## without a domain

In your own copy, change `"workers_dev": false` in wrangler.jsonc to `true`. After the next deploy
Cloudflare shows a name that ends in `workers.dev`. That is then the `hostname`, and there is no
`tunnel`. Handles below it are not possible. Browser Integrity Check cannot be switched off for such a
name, so some apps and servers may be refused with Error 1010 and nothing can be done about it. Which
ones is not known. The accounts' identities name the server, so changing to a domain of your own later is
a move and more than a setting.

## limits

- The free plan has 100,000 requests a day for Workers and as many for Durable Objects. One request to
  the server is one of each, and every 20 messages that the board sends count as one more of the
  second, which makes 6 to 10 for 1 MB of pictures (reckoned). So the second usually runs out first.
  Anybody can use them up by asking often enough, and then the server is away until midnight UTC.
- Cloudflare takes uploads of up to 100 MB on the free plan.
- The board has places for six requests at once, four of them for one address, and for five readers of
  its events. Who finds no place waits for up to 10 seconds.
- A client that holds up its own request loses its place to one that waits. That is judged by speed: less
  than 8 KB a second over a while is too slow, and single pauses do not count. At that speed six clients
  still use about all that a board has on a slow link, so nobody holds all places for nothing. A phone with
  hardly any signal, or one that is asleep in the middle of a download, can lose its place by this.
- If all five places for readers are taken and another comes, the one that has been there longest, if for
  more than a minute, is closed and can come back with its cursor. So strangers who want all five have to
  come back all the time, but they can make it hard for others to stay.
- What was sent and not yet taken by slow clients is kept in the object's memory, of which Cloudflare gives
  128 MB. Ordinary answers may take 16 MB of it after their place was given back, and the latest is dropped
  beyond that. Readers are not let in any more once they were given 48 MB.
- When Cloudflare restarts the object, which it does as it likes, whatever is under way breaks off and
  the board dials again. Events that readers had not yet got come with their cursor.
- A request whose client has gone may still be carried out, if the client only closed the connection
  while it waited for a place.
- The free plan's limit of computing time is 10 ms for a request to a Worker. For a Durable Object one
  page says 30 seconds for each message, and another gives the same limits as for Workers. The work for
  each single message that was measured is [below both](#the-tests). If Cloudflare should count a whole
  answer as one, pictures of more than about 1 MB and large exports could break off, which a client would see.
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
WrongKey, 404 another version, 409 Taken, 426 no upgrade, 503 NoKey, or 503 ServiceUnavailable with
Retry-After if the far end itself cannot run, each with JSON `{"error","message"}`.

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

The board is closed with 1001 silent, 1002 a rule was broken, 4001 replaced or 4003 another key, which is
also what it gets when the key was deleted. Readers are closed with 1001 come back with your cursor, or 1008
a reader only listens.

### what a client sees

| case | answer |
| --- | --- |
| no board | 503, Retry-After 30 |
| no place within 10 s, or RESET 1 | 503, Retry-After 5 |
| readers have not read what they were given | 503, Retry-After 60 |
| a changed key that is not everywhere yet | 503, Retry-After 30 |
| Cloudflare does not let the object run, or stops it | 503, Retry-After 60 |
| the board or the stream lost before the answer's head | 502 |
| lost after the head | a connection that breaks, never a clean end |
| a head over 16,384 bytes | 431 |
| the first 32,768 bytes of a body, or all of a shorter one, are not there in 30 s | 408 |
| any 5xx to a browser's question whether a page may ask (OPTIONS) | 204, so that the page gets to read the 503 |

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
- OPEN with the flag 1 is sent only for a GET of `/xrpc/com.atproto.sync.subscribeRepos` that asks for a
  WebSocket, since the server has no other. What asks for one elsewhere is an ordinary request and comes
  without the wish.
- A body of up to 32,768 bytes always comes with its length, also if the client sent it in chunks.
- No extension of WebSocket is agreed to, so nothing comes packed.
- After a Close the board should answer it and close the connection itself. workerd leaves it open for 10
  seconds more.
- `Host` is the name from the request's address, in small letters. Values of headers are UTF-8, in both
  directions.
- Each message for a reader has to be one WebSocket frame, unmasked, of at most 8 MB. Anything else is
  RESET 3. A reader gets 8 MB in one connection and is then closed with 1001.
- The first message that a reader sends closes it with 1008. Its pings are answered by Cloudflare and do not
  count.
- A reader may lose its place to another after a minute, and before the server's 101 it is measured like any
  other request. Either way the board gets RESET 0.
- `x-tunnel-yield` counts only if it is exactly `1`.

## the tests

They need Linux, Node.js 22 or later, `unshare`, and workerd, which is 154 MB:

```sh
cd deploy/tunnel
npm install --no-save --no-package-lock workerd@1.20261229.1
npm test
```

Or set `WORKERD` to where the program is. Without it the tests fail and say so. They take about a
minute and run in a network of their own that has only the loopback in it. Where making one is not
allowed to everybody, as on some versions of Ubuntu, they have to run as root.

A stand-in for the board notes whatever the far end does against the frames above. Behind it is a small
made-up server. The tests go through answers, uploads, cuts, forged headers, the key and its changes, places,
slow clients, readers and a sleep of the object.

What it costs is measured too, one message at a time, as processor time of the thread that far.js runs in.
That is more than Cloudflare counts, since the same thread reads and writes the connections here.

| one message | middle | most |
| --- | --- | --- |
| a small request, all of its messages | 0.8 ms | 1.9 ms |
| a post of 30,000 bytes, all of its messages | 1.3 ms | 3.1 ms |
| 8 KiB of an answer | 0.4 ms | 0.6 ms |
| the same while 128 requests wait | 0.4 ms | 0.7 ms |
| an event of 5,000 bytes | 0.4 ms | 0.8 ms |
| the last 8 KiB of an event of 2 MB | 2.6 ms | 2.7 ms |
| the message that wakes the object | 1.3 ms | |

That is one run on a shared server processor (x86-64). Cloudflare's computers will give other figures.

Cloudflare closes the connection of a reader that sends more than 32 MB at once, and hands on anything up to
that. Such a message cost 11 to 156 ms in a trial, before far.js gets to close the reader. That cannot be
helped from here, and nobody gets to do it twice in one connection.

Cloudflare's own front, its limits and the steps above are not covered by any of this.

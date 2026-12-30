# trying it with the Bluesky app

Step 4 of the [build plan](build-plan.md) is done when a post with an
image, a video, a custom feed and a direct message all work from the
official app. That check needs a phone, a public host name and an account
in the PLC directory, none of which the work so far has had. These are the
steps for running it, from an empty machine to a server that comes back by
itself after a power cut.

**Nobody has run them on the internet yet.** On 25 December 2026 they were
followed word for word on a fresh Ubuntu 24.04, in a closed network with
stand-ins for what is out there; [below](#what-was-tried-and-what-was-not) is
what that shows and what it does not. The first real run will find what it
missed. Use a throwaway account.

The order matters. Making the account publishes its DID for good, so
whatever can be looked at before that is looked at before: the name, the
ports, the certificate and the clock.

Wherever `pds.example.com` stands, write the server's own name.

## what it needs

- A machine that stays on and runs Linux with systemd: a small rented one,
  a Pi or anything else. The internet has to reach it on ports 443 and 80.
  At home that means having the router pass both on to it, and a line with
  an address of its own, which not every home line has.
- A host name for it, say `pds.example.com`, with its DNS pointing there: an
  A record for IPv4, and an AAAA record only if IPv6 gets through as well.
- [Caddy](https://caddyserver.com), which gets a TLS certificate and passes
  requests on. The server speaks plain HTTP and expects to be reached only
  through a proxy. [Another one](#another-proxy) has more to be told.
- `curl` and `jq`.
- A phone with the Bluesky app, and a second, ordinary Bluesky account: to
  see from elsewhere what the first one posts, and to write messages to.
- The program, built for the machine, and `deploy/solarpds.service` from this
  repository. `cargo build --release` leaves the program in
  `target/release/solarpds`; it takes Rust, of which `rustup` installs the
  right version by itself, and a C compiler (`sudo apt install
  build-essential`). A Pi is given one that was built elsewhere:
  `tools/build-static.sh aarch64` puts a single static file in
  `target/aarch64-unknown-linux-musl/release/solarpds`. That needs Zig too;
  the head of the script says how to get it. With `x86_64` the script makes one
  for a rented machine too small to build on. There is nothing ready to
  download.

## the name, the ports and the certificate

Caddy comes first, with nothing behind it yet. Its site says how to install
it; on Ubuntu 24.04 `sudo apt install caddy` does, and has it start at boot.
Then, on the machine:

```sh
sudo tee /etc/caddy/Caddyfile <<'end'
{
	admin off
}
pds.example.com {
	reverse_proxy 127.0.0.1:583
}
end
sudo systemctl restart caddy
```

Every password goes through Caddy, and from there to whatever listens on that
port. Two things here keep both out of the hands of anybody else who has a login
on the machine, and of another service on it that has a hole. One is `admin
off`: without it, Caddy takes a whole new configuration from anybody who asks it
on the machine itself. With it `systemctl reload caddy` does not work, so after
a change it is `restart`. The other is the port: one below 1024 can be taken
only with leave from the system, which the service file below gives to the
server and to nobody else.

Now look at it from outside: from a computer somewhere else, since from the
same machine or the same home it can seem to work when it does not.

```sh
curl -i https://pds.example.com/
```

This has to say `HTTP/2 502` and `server: Caddy`. The 502 is what is wanted.
The name led here, the port is open, the certificate is good, and there is
nothing behind Caddy yet. With no computer elsewhere, open the address on a
phone that is not on the Wi-Fi: an empty page or one about an error 502, and no
warning about the connection. Anything else has to be put right before going
on:

| what `curl` says | what to look at |
| --- | --- |
| `Could not resolve host` | the DNS record: it is not there, or not to be seen yet |
| `Failed to connect`, or nothing for a long time | port 443: the router, a firewall, the address in the record; or Caddy is not running |
| `tlsv1 alert internal error` | Caddy has no certificate yet. It has to be reached from outside to get one. It tries again by itself, a minute later the first time, and `sudo journalctl -u caddy` says why it failed |
| another answer, or another `server:` | the name leads to somebody else, or Caddy has not taken the new file |

## the program, its user and the clock

Copy the two files, `solarpds` and `solarpds.service`, to the machine. There:

```sh
sudo install -m 755 solarpds /usr/local/bin/
sudo useradd --system --home-dir /var/lib/solarpds --shell /usr/sbin/nologin solarpds
sudo install -d -m 700 -o solarpds -g solarpds /var/lib/solarpds
```

The server runs as a user of its own, `solarpds`, whose folder nobody else
can look into. **Every command on the store is run as that user**, with
`sudo -u solarpds` in front. Without it the program says that the store cannot
be opened. With `sudo` alone a new store belongs to root, and it is the server
that cannot open it. If that has happened, this puts it right:

```sh
sudo chown -R solarpds: /var/lib/solarpds
```

The other documents write `solarpds accounts store.db` for what is `sudo -u
solarpds solarpds accounts /var/lib/solarpds/store.db` here. A file that such a
command reads or writes has to be where that user can get at it, and your home is
not such a place.

Then the clock:

```sh
timedatectl
```

It has to show the right time and say `System clock synchronized: yes`. What is
written here is dated and numbered by the clock, starting with the account
itself, and cannot be dated again. Bluesky's relay refuses what is more than
five minutes ahead of its own clock, so an account made while this one was far
ahead stays unseen until that day. The server writes nothing while [it
hears](server.md#a-clock-that-is-wrong) that its clock is ahead, and there is [a
command](store.md#the-numbers-of-events) for an account that was written to
before that. Whoever can alter what the machine is sent can also put its clock
wrong, unless the time is asked for with NTS, which chrony can do and systemd's
own service cannot.

A machine that does not keep the time while it is off, as most Pis do not,
starts with an old one and gets the right one from the network a little later.
Have the server wait for that:

```sh
sudo systemctl enable systemd-time-wait-sync.service
```

That is for a clock which systemd sets, as on Ubuntu 24.04. Where chrony does,
the service is `chrony-wait.service`. Leave it out on a machine that is never
given the time by the network: systemd's would keep the server waiting for ever.

## the account

This is for an account that is new. To bring one that you have, from Bluesky or
another server, [move it here](moving.md#i-want-to-bring-my-account-here) in the place
of what follows, and come back for the app passwords.

`create-account` makes the account and its `did:plc` in one step. It signs
the DID's first operation with a rotation key the store keeps, names a new
key for the repo, and sends the operation to the PLC directory. Sending it
makes the DID public, for good: the directory keeps every DID's history,
and a mistake can be corrected by a later operation, not taken back.

Whoever holds the store can move the account anywhere. A recovery key of
your own, listed first, lets you take it back without the store:

```sh
recovery="$(solarpds plc key recovery.key | grep -o 'did:key:.*')"
echo "$recovery"
```

The key is one line in `recovery.key`, which only you can read, and what the last
line prints is its public half. With that key [`recover`](moving.md#my-board-died)
has the account back when the machine is gone, or [when somebody has taken
it](moving.md#having-an-account-back).

Then the account, with the handle the host name itself, which the server
can vouch for without any DNS record of its own:

```sh
sudo -u solarpds solarpds create-account /var/lib/solarpds/store.db \
  --handle pds.example.com --hostname pds.example.com --recovery-key "$recovery"
```

It says which DID it has begun, and then that it made the account, or why it did
not. Between the two a directory that does not answer can keep it waiting for a
minute and a half. Whatever else it says, or if it was cut off, the very same
command again goes on with the DID it has begun, or begins another if nothing of
that one was sent, and never publishes a second one. A new terminal has forgotten
`$recovery`, so there the commands above come first once more: with
`recovery.key` still there they make no other, and print the same key again. If
the handle leads to another DID already, it stops before anything is sent.

Once the account is made, keep `recovery.key` somewhere other than the machine,
with the DID written beside it, and delete it there.

Without `--recovery-key` the store's key is the only one, and the store is then
all there is to have the account by.

Being the first here, it is the owner of the box as well, which the command says too: [two
more pages](#an-app-that-uses-oauth) are for that account.

Then what the app will need: app passwords, an ordinary one and a privileged
one, which direct messages take, and the date of birth, in the last line. Each
password is printed once. The first command puts the DID into `$did`, which is
used further down as well, and has to be typed again in a new terminal. The other three
can wait for a browser: once the server runs, and with [the account's own
password](#an-app-that-uses-oauth), app passwords are made at `/account/passwords` and the
date is given at `/account/settings`.

```sh
did="$(sudo -u solarpds solarpds accounts /var/lib/solarpds/store.db \
  | awk '$2 == "pds.example.com" { print $1 }')"
sudo -u solarpds solarpds app-password /var/lib/solarpds/store.db "$did" create phone
sudo -u solarpds solarpds app-password /var/lib/solarpds/store.db "$did" \
  create phone-messages --privileged
sudo -u solarpds solarpds birth-date /var/lib/solarpds/store.db "$did" 1990-01-31
```

An app that signs in with an app password may neither see the date of birth nor
set it, here as in the reference, so if the app asks for it, it cannot keep the
answer. The command can. Apps are told only whether the person is over 13, 16
and 18.

Make a copy now, while nothing has the store open and its folder can simply be
packed up:

```sh
(umask 077; sudo tar -C /var/lib -c solarpds > solarpds-copy.tar)
```

It has every key in it, and nothing in it is encrypted. Take it off the machine,
to where nobody else can read it. If it is ever lost, there is [something to
do](power.md#if-a-copy-or-the-card-is-lost). Once the server runs, a copy takes
[a little more](power.md#making-a-copy).

## the server

```sh
sudo cp solarpds.service /etc/systemd/system/
sudo sed -i 's/--hostname [^ ]*/--hostname pds.example.com/' /etc/systemd/system/solarpds.service
sudo systemctl daemon-reload
sudo systemctl enable --now solarpds
sudo systemctl status solarpds
```

It should say `active (running)`, with `listening on 127.0.0.1:583` among the
last lines. From now on it starts at boot, and again five seconds after it ends
for whatever reason. If it does not run,
[the log](#keeping-it-running) says why. From outside:

```sh
curl https://pds.example.com/xrpc/_health
curl https://pds.example.com/.well-known/atproto-did
```

The first prints a version, and an error with it if the server cannot read its
store. The second prints the DID, which is how others find out whose handle
`pds.example.com` is.

In a terminal, `sudo -u solarpds solarpds serve /var/lib/solarpds/store.db
--hostname pds.example.com` is the same server until the terminal is closed, but
it listens on port 2583, where nothing comes from outside: the leave for the
other one is the service's.

## the relay

Nothing written here reaches Bluesky's AppView, and so anybody's app, until a
relay reads the server's firehose. `--crawl bsky.network`, in the service file,
has the server ask Bluesky's relay to do that when it starts, and
[again](server.md#asking-relays) after something has been written. Ask the relay
what it has made of it:

```sh
curl "https://bsky.network/xrpc/com.atproto.sync.getHostStatus?hostname=pds.example.com"
```

| `status` | what it means |
| --- | --- |
| `active` | It reads this server, or has begun to try. `seq` is the number of the last event it has read, and -1 until there is one |
| `offline` | It could not reach the server for about five minutes and has given up. It comes back once it is asked, and says `active` again a few seconds later. If `seq` is -1 it says so only once it has read an event, though it may be reading by then |
| `idle` | It has read an event with a later number than any here, as when this server's clock was once far ahead and the store is a new one since, and has stopped reading. What is written meanwhile never gets to it. The server's log says so too, and names [the command](store.md#the-numbers-of-events) that has it read on |
| `throttled`, `banned` | Whoever runs the relay has decided so. To an ask, one that has banned the server answers `500` and no more, and so says the server's log |
| no status, but `HostNotFound` | It was never asked, or could not reach the server when it was, or takes no more new servers today. The server's log has its answer, which is no more than `500` in the last case |

The server asks again by itself. To have it ask at once, start it again with
`sudo systemctl restart solarpds`. That is the better way if `seq` is -1 or there is
`HostNotFound`: a relay that has read nothing here yet is then [told of what was
written before](server.md#asking-relays) as well, for up to three days back. Asked by
hand, it is told only of what is written next:

```sh
solarpds request-crawl bsky.network --hostname pds.example.com
```

What the relay has of the account is another question:

```sh
curl "https://bsky.network/xrpc/com.atproto.sync.getRepoStatus?did=$did"
```

This says `"active":true` and a `rev`, which is the `revision` that
`sudo -u solarpds solarpds accounts /var/lib/solarpds/store.db` shows, also before
the first post. If it says `RepoNotFound`, `account not found`, the relay has begun
to read without having been told of the account, as when it was asked by hand. It
hears of it with the first post, or, if `seq` is -1, once the server is started again.
If `seq` is something else, or the `rev` stays an older one, this has it told at once:

```sh
sudo -u solarpds solarpds announce /var/lib/solarpds/store.db "$did"
```

These are the answers of Bluesky's relay code. Whether `bsky.network` itself
gives them has not been checked.

## the app

In the Bluesky app, sign in, choose a custom hosting provider and give
`https://pds.example.com`, then the handle, `pds.example.com`, and an app
password. With the privileged one, direct messages should work too.

What to try, in the order the build plan names them: a post with an image;
a video (the app hands it to Bluesky's video service, which uploads it here
with a token this server signed); a custom feed; a direct message. Then the
timeline, notifications and a profile edit. Look at the posts with the second
account as well: only that shows that they got out.

A new post may be missing at first, from the account's own profile too, and a
changed name or picture may be the old one still. The app shows what Bluesky's
AppView has, and a post gets there by way of the relay; the reference fills the
gap with what it knows itself, and this server does not. It should be a matter of
seconds, though nobody has measured it. If it is still missing after a few
minutes, ask the relay the two questions above:

- `getHostStatus` does not say `active`: the relay is not reading. Ask it to.
- `getRepoStatus` says `RepoNotFound`, or has no `rev`, or an older one than
  `solarpds accounts`: the relay reads the server but has not taken the post. Look
  at the clock, and at the server's log. If `seq` is -1, start the server again. If
  not, `solarpds announce`, as above.
- Both are as they should be: the post is out, and what is missing is on the way
  from the relay to the AppView, where nothing here can help.

## an app that uses OAuth

Apps that ask only for a handle, atpota.to among them, send the browser to
this server to ask whether they may come in. That takes the account's own
password, which is not an app password:

```sh
sudo -u solarpds solarpds password /var/lib/solarpds/store.db "$did"
```

Give the app the handle. It should open a page at
`https://pds.example.com/oauth/authorize` that names the app and says what
it asks for; the password and Allow bring the browser back to the app.
`https://pds.example.com/account`, with the same password, has [what else there
is](oauth.md#the-places): the apps let in, each with a button that signs it out, and
the app passwords, which can be made there too. Under Settings there are another password,
another handle, [codes from an authenticator app](oauth.md#sign-in-codes) and the way to
switch the account off and on. [OAuth](oauth.md) says what is known to be missing.

If the app keeps things in [spaces](spaces.md), such as an album for a few or
a room for members, the same page says which and what it may do there. An
account made as above has what that takes. One from before this server had
spaces does not: `serve` says so when it starts, and `solarpds spaces on` sees
to it. An app that somebody signed in to before that has to be signed in to
again. To see what is there afterwards:

```sh
sudo -u solarpds solarpds spaces list /var/lib/solarpds/store.db "$did"
```

Two more pages, Power and The box, are for the owner of the box alone. That is the first
account that was made here, unless [`solarpds owner`](power.md#who-sees-them) has named
another. In a store from before 29 December 2026 it names the first as well.

The box has how the machine and the server are, and who has an account here. Power says
that nothing has been read yet, until something [reads a battery](battery.md).

## the front page

Whoever opens the server's address in a browser sees its name, and under that "A personal
data server for atproto." That is true whatever it runs on. To say what yours is, give it a
line of your own:

```sh
sudo -u solarpds solarpds front-page /var/lib/solarpds/store.db 'In a cupboard under the stairs. It runs on the sun.'
```

It is there from the next time that the page is loaded. Up to 300 characters, as plain text:
an address in it is no link. It cannot begin with a hyphen. With an apostrophe in it, put it in
double quotation marks, and leave out `"`, `$`, `` ` ``, `\` and `!`, which a shell takes for
more than themselves there. The command says back what stands. Without the line it only says
that, and with `--default` in its place the usual one is back. The box shows it too, in the
command that changes it. The owner of the box can change it at `/account/settings` too.

## a page of your own

An account can have a page with its posts, for people who are not on Bluesky or would rather
not go there. It is off until you switch it on, at `/account/settings` under "A page of your
own". It is then at `https://pds.example.com/@alice.example.com`, with your handle after the
`@`. The server's front page links to it, as to the first 50 pages that there are. If your
handle leads to this machine, as `alice.pds.example.com` does
[below](#a-handle-below-the-servers-name), a browser finds the same page at that name alone.

It has your picture, name and description, and your posts from the newest on, up to twenty at
a time. Links, pictures and link cards are there. A video is a link to Bluesky, since sending
one to everybody who comes by would take too much, and so is whatever else this server cannot
show, such as a list. Answers to other people are left out, because what they answer is not
here to read. So are likes and reposts. Each post has an address of its own.

**It can be followed in a feed reader**, by the link at the top or by giving the reader the
address with the `@` in it. At the bare name of your handle a reader that does not ask for a
web page is given a line of text and no feed. The feed has up to twenty posts out of the newest
500 that you wrote, answers included. A reader that asks again when there is nothing new is
told so in a few hundred bytes.

- **All of it was public before**, for programs that know how to ask. A page is easier to
  find. Search engines are asked not to list it.
- **If you ask apps not to show you to people who are not signed in**, which the Bluesky app
  has a setting for, nobody sees the page either, and the settings say why. Nor does the page
  show the pictures of a post that you gave a content warning.
- **Visitors take power.** Unless the server is [awake](power.md#the-states) the pictures are
  links with their descriptions, and load when somebody asks for one. In the feed they are
  always pictures, and a reader may load them at any time.
- **Switched off, it is not gone at once.** A browser may keep the page and the feed for five
  minutes and a picture for a day, and so may a cache in front of the server, which gives them
  to anybody. A feed reader keeps what it has fetched for as long as it likes, also a post that
  you have deleted since.
- **With another handle** the page and its posts are at another address, and the old one leads
  nowhere. The feed's own address has your DID in it, so whoever follows it goes on getting it.
  After a move to another server there is no page here any more.
- There is no script on it and no cookie, and nothing counts who comes by.

The page was looked at in Chromium, as wide as a computer and as narrow as a phone. The feed was
read by an XML parser and by no feed reader yet.

## a handle below the server's name

Somebody else in the house can be `alice.pds.example.com` without a domain of their own. The
server answers for every handle below its own name that an account here has. What it takes is
that the name leads to the machine and that Caddy has a certificate for it:

- **The DNS** has a record for `alice.pds.example.com` like the one for `pds.example.com`: the
  same address, or a CNAME that names `pds.example.com`.
- **Caddy's file** has the name beside the first, in the line that begins the block:
  `pds.example.com, alice.pds.example.com {`. Then `sudo systemctl restart caddy`.

`curl -i https://alice.pds.example.com/.well-known/atproto-did` then says 404 from the server, and
not an error about the certificate. After `solarpds create-account` with `--handle
alice.pds.example.com --hostname pds.example.com` it says the DID. An account that is here already
takes such a name at `/account/settings`.

One line per name is enough for a household. A record and a certificate for `*.pds.example.com`
would do for all of them, but a certificate like that is only given to whoever can change the DNS
by a program, which takes a build of Caddy with a part for your DNS provider. None of this was
tried on the internet. That the server answers by the name it is asked for, the tests check.

## keeping it running

The comments in [`deploy/solarpds.service`](../deploy/solarpds.service) say what
each line is for, among them what is closed to the server so that a fault in it
opens as little as can be.

- **The log** is systemd's journal: `sudo journalctl -u solarpds`, with `-f` to
  watch it and `-b` for what there is since the machine started. The server
  writes there what it could not do, and little else. Where there is no folder
  `/var/log/journal`, the journal is gone after a restart.
- **After a restart** of the machine the server is there without anybody
  signing in. Try it once, with `sudo reboot`, and look from outside.
- **Set up before 26 December 2026?** Then the server listens on port 2583, and
  Caddy's admin address is open to everybody on the machine. Put the service
  file there again, [as above](#the-server), and the Caddyfile, [as
  above](#the-name-the-ports-and-the-certificate), with whatever you had changed
  in either. If `sudo systemctl cat solarpds` shows a second `ExecStart` line, as [a
  box with a supervisor](power.md#with-systemd) has, that one counts, so put
  `--listen 127.0.0.1:583` in it as well, with `sudo systemctl edit solarpds`. Then
  restart both, one after the other: with only one of them changed, Caddy answers
  502.
- **Other options**, such as a second `--crawl`: change the line in
  `/etc/systemd/system/solarpds.service`, then `sudo systemctl daemon-reload`
  and `sudo systemctl restart solarpds`. If `systemctl cat solarpds` shows a second
  `ExecStart` line, as after `--copy-to` or with a supervisor, that one counts: change
  it with `sudo systemctl edit solarpds`.
- **A full disk** stops all writing, and signing in. Apps are told so, and the
  log says `database or disk is full`. Find what fills it, with `df -h` and `sudo
  du -xh / | sort -h | tail`. What the server has open for somebody who is reading a
  [large repo in a space](spaces.md#what-is-bounded) is not in that list, and goes
  when they have read it or when the server is restarted. If it is an app that fills
  it, sign it out: `sudo -u solarpds
  solarpds app-password /var/lib/solarpds/store.db "$did" revoke phone`. If more
  than one may be at it, or you do not know which, run `sudo -u solarpds solarpds
  wind-down /var/lib/solarpds/store.db` first, which closes writes for all of them,
  and the same with `wake` once it is over and there is room. The server [keeps a
  little room](store.md#what-is-there) for commands that end something, enough for
  several; the account's page has no use of it. Once there is room again, start the
  server again, so that it keeps as much for the next time. That also gives back
  what an app's tries have used up meanwhile of [what may be written in an
  hour](server.md#how-much-may-be-written).
- **An update** is another program in the place of the old one. The first
  command of a newer one, even one that only shows something, may change the store
  so that the older one refuses it from then on. So keep both the program and the
  folder as they were until the new one has shown that it works. The copy has
  every key in it, and is closed to others as the folder is. The second line takes
  away the copy from the update before, or this one would end up inside it. So do
  not run these again until you are sure of the last update.

  ```sh
  sudo systemctl stop solarpds
  sudo rm -rf /var/lib/solarpds.before
  sudo cp -a /var/lib/solarpds /var/lib/solarpds.before
  sudo cp -a /usr/local/bin/solarpds /usr/local/bin/solarpds.before
  sudo install -m 755 solarpds /usr/local/bin/
  sudo systemctl start solarpds
  ```

  To go back, which loses here what was written since. If you have gone back
  before, `/var/lib/solarpds.newer` is still there and has to go first, or the
  store is not put back:

  ```sh
  sudo systemctl stop solarpds
  sudo mv -T /var/lib/solarpds /var/lib/solarpds.newer
  sudo mv -T /var/lib/solarpds.before /var/lib/solarpds
  sudo cp -a /usr/local/bin/solarpds.before /usr/local/bin/solarpds
  ```

  Then there is what to do [after a copy is put
  back](power.md#after-a-copy-is-put-back), which ends with starting the server. A
  program from before 25 December 2026 numbers what is written by counting, and
  not [by the clock](store.md#the-numbers-of-events). If it takes the place of a
  newer one, Bluesky's relay says `idle` and reads nothing until the newer one is
  back.
- **Readings of a battery**, if you have [the helper](battery.md) for them or the
  timer, need nothing more in either: both shut and open with the server, so that
  nothing is written while the store is copied. After going back to a program from
  before 26 December 2026, stop the helper as well: that program refuses each reading.
  Since 29 December 2026 how full the battery is stands on the front page, for everybody:
  [what that tells](power.md#who-sees-them).
- **Pictures on another disk.** `/var/lib/solarpds/store.db.blobs` can be a link
  to a folder there. The service may write in its own folder only, so the other
  has to be named: `sudo systemctl edit solarpds`, and under `[Service]`
  `ReadWritePaths=` with where the link leads, then `sudo systemctl restart
  solarpds`. The same goes for the store itself: without that line the server says
  that it cannot be opened, and `Read-only file system`.
- **A box that runs from a battery** has [more to it](power.md#with-systemd).
- **To go to another server**, of this kind or another, or to have an account back
  after a machine has died: [moving an account](moving.md).
- **To end it**, while the server runs: `sudo -u solarpds solarpds deactivate
  /var/lib/solarpds/store.db "$did"`, which relays hear of, and a little later
  `sudo systemctl disable --now solarpds`. To take away all that the account has
  here as well, `solarpds delete-account /var/lib/solarpds/store.db "$did"
  --still-named-here` comes between the two. It asks for a yes, and cannot be taken back. The DID stays
  in the directory for good, and without the store or the recovery key nobody can
  change it again.

## another proxy

Only Caddy has been tried in front. Another one has to:

- get the certificate for the name, and renew it;
- pass requests on to `127.0.0.1:583`, where the service file has the server
  listen, and take no orders from others on the machine;
- leave the `Host` header as the client wrote it, or the server does not know
  its own name and answers 404 when others look up the handle;
- pass WebSocket connections on, which the firehose is;
- write the client's address into `X-Forwarded-For`, by which the firehose and
  signing in tell one stranger from another;
- speak HTTP/1.1 to the server, since a repo is not sent over 1.0;
- take uploads of up to 128 MiB, and request lines of up to
  [8,020 bytes](oauth.md#using-it).

Look at each of them: a proxy may do none of this unless it is told to.

## what is most likely to go wrong

- **The way in.** A home line, a router and a firewall each have a way to keep
  the port closed. That is why the look from outside comes first.
- **The relay.** It has to reach this server over the internet, and drops one
  that it cannot reach for about five minutes. Nothing here has been read by a
  relay on the internet.
- **An old handle, or none.** Relays and apps keep for a while what they once looked
  up. If the DID and the domain say what they should, `sudo -u solarpds solarpds
  announce /var/lib/solarpds/store.db "$did"` tells them to look again. It also brings
  a relay that [has missed something](#the-relay) to where the account stands. An app
  that has lost a post which the relay has does not get it by that.
- **The clock.** Tokens, revisions and record keys come from it. See
  [above](#the-program-its-user-and-the-clock).
- **The AppView, the chat service and feed generators.** Each checks the
  service tokens this server signs by looking up the account's DID. The
  tokens pass the reference's own verifier; the real services have not
  seen one. A refusal only in the first minutes may mean that a service has yet
  to hear of the DID.
- **Video.** The video service may refuse an account that is very new, or that
  has no confirmed email address, which none here has. That is a guess, and would
  say nothing about this server.
- **OAuth.** No app on the internet has signed in here. The server has to
  fetch what the app says about itself, over TLS 1.3 only, and an app whose
  host speaks nothing newer than 1.2 cannot be let in.
- **Spaces.** No app that people use has kept anything in one here. Where
  others are in the space, this server and theirs have to reach each other over
  the internet, and that has been done only on one machine.
- **What the app offers and this server does not do.** Another handle and another
  account password are had at [`/account/settings`](oauth.md#settings), or at the
  machine with `solarpds plc change … --handle` and `solarpds password`. Deleting the
  account is done at the machine only, with `solarpds delete-account`. A new app password is
  made on the page [`/account/passwords`](oauth.md#the-places) or with `solarpds
  app-password`: an app can only list and revoke them. The app is told so when it asks.
  There is no email address here.

Anything that goes wrong is worth writing down with the commands that led
to it, and with what the log had to say.

## what was tried and what was not

All of it on one machine, on 25 December 2026:

- **The machine** was a fresh Ubuntu 24.04 in namespaces of its own: its own
  systemd as the first process, its own Caddy (2.6.2), and somebody who may use
  `sudo`.
- **The internet** was a second network at the other end of one wire. The names
  on this page led there to an authority that gives out certificates as Let's
  Encrypt does, and looks at port 80 first; to the reference's PLC directory; to
  Bluesky's relay code of 30 November 2026, in a small program around it; and to
  stand-ins for the AppView, the chat and video services and a feed's maker,
  which check the service tokens with the reference's own verifier.
- **The program** was a release build that trusted the authority of that network
  as well.

Every block of commands on this page was run, in this order, by a script that
reads them from the page. The three which are not for everybody, putting the
owner right, an update and going back from it, were run by hand. Two came later: the one with
`announce`, on 28 December 2026, and the one with `front-page`, on 29 December. Both commands
have been run, but not on such a machine and not beside a server that systemd had started. The
pages for settings and the handle below the server's name came on 29 December as well.

What can go wrong was brought about as well:

- **The way in:** a name that is not there, a closed port, and an authority out of
  reach.
- **The account:** `create-account` stopped by Ctrl-C and by the plug, with the
  line down, with a directory that does not answer, and with the disk full at
  nineteen different points. Each time nothing had been published, or the same
  command finished with the same DID. A handle that leads to somebody else, and
  two and three accounts in one store.
- **The clock:** 230 days behind and at 1970, the directory's certificate was
  refused and nothing was published. Twenty minutes ahead, the account was made,
  and the relay took none of its posts, also once the clock was right again. One
  that came late kept the server waiting, with a stand-in for what sets it.
- **The relay:** a line that was down until the relay had given the server up. It
  was asked again by itself, twenty minutes after it had been asked last, and took
  what had been written meanwhile. It was also brought to say `idle`, by a copy
  put back after the clock had been ahead, and read again when it was asked less
  than five minutes before the time that the log had named. In another run it read
  on after `solarpds number-past`, an hour before that time.
- **The machine:** the plug, `sudo reboot`, a server that was killed, a store made
  by root, a full disk under a running server, the pictures in a folder elsewhere,
  and the copy unpacked and read. Pulling the plug here ended every program at
  once. A real power cut can also take what the disk had not written yet.
- **An update** from a program and a store of before the numbers went by the
  clock, and the way back.

The app's part was done with `curl`, which asked as the app does for a post with an
image, a video, the timeline, a feed and the list of conversations. The
reference's OAuth client signed in by way of Chromium.

After the last changes the whole page was followed again, once with the program
built for that machine and once with the single static file, which was also signed
in to with the OAuth client. Then a copy was put back, and the relay had the next
post. What can go wrong was brought about again a few small changes earlier, and a
store on a disk that may not be written on as well. Not tried again since the first
time: waiting, after `idle`, for the time that the log names.

On 26 December 2026 the page was followed again, since the port, Caddy's file
and the service file had changed, with the program built for that machine and
with an older one as a single static file. The account, the relay, the app's
part, the OAuth client, an update, the way back, pictures on another disk, `sudo
reboot`, the plug, and the two units for [a box with a
supervisor](power.md#with-systemd) went as before. So did the change from the
service file of the day before to this one. Somebody else with a login on the
machine, and no rights, tried to get the owner's password on its way. With the
files as they had been that worked in two ways, by way of Caddy's admin address
and by being first at the server's port while it was started again. With these
files neither did.

Not tried there: the relay's `throttled` and `banned`, which are read from its
code; and the two `SocketBind` settings of the service file, which that kernel
cannot see to and systemd passed over without a word.

Not tried at all: a phone, the Bluesky app, a real name server, Let's Encrypt,
`plc.directory`, `bsky.network` and the services behind it, a home line, a Pi, and
any Linux but this one. The service file passes the check of systemd 257 as well
as 255.

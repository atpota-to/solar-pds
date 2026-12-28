# What the reference has and Solar PDS does not

> Research note, 27 December 2026: every feature of Bluesky's own server that is missing here, and which of them could be added without making this server noticeably larger, hungrier or slower. The reference is `@atproto/pds` 0.7.3, the version in the [side-by-side measurements](measurements/side-by-side); ours is commit 05dfc93. Three AI agents went through the reference's code, one area each, method by method and setting by setting. Three others checked each entry against the code of both servers, corrected it and estimated its cost. Nothing on this list was built, so **every size below is an estimate**, made by comparison with earlier steps of this project whose size was measured. What is said about how the Bluesky app behaves is from memory unless it says otherwise.
>
> *Since:* on 28 December 2026 the twelve small ones were built. [What they came to](#what-they-came-to) has the size of each beside its estimate.

## In short

Someone who signs in to an app, posts, reads, uploads pictures, moves their account or uses spaces finds little missing. Nearly all of what the reference has beyond that is for a host with strangers on it: sign-up, invite codes, email, takedowns, an admin password.

Twelve things look small enough and useful enough to add. Together they would come to something like 11 to 24 KB on a program of 3.7 MB, with nothing at rest: no thread, no timer, no more than a few KB of memory while they work. The most useful of them is reaching any service an app names, which people who use other moderation services need.

Two larger things are worth a thought later: showing one's own newest posts before Bluesky has read them, and changing the handle from the app.

How much fits depends on one number. The ceiling for the ARM program is 3,740,000 bytes ([budgets.toml](../budgets.toml)) and at the commit above it had 27,416 left. The two changes made after that commit, to exports and to connections to the AppView, drew on the same room.

*Since:* those two took 8,448 bytes and the twelve 12,928, so 6,040 are left. Whatever comes next will need a higher ceiling, with a reason for it, or something taken out.

## Small and useful

In the order I would add them.

| What the reference does | Without it | About how much | The catch |
| --- | --- | --- | --- |
| **Finds any service an app names.** An app says "send this to that moderation service, or that AppView" by its DID, and the server looks up where it is | Works for Bluesky's own services and for those the owner typed in with `--service`. Anything else is refused, for a reason the person using the app cannot see | 6 to 12 KB, and one lookup an hour for each service in use | The server then calls addresses that others wrote. The guard against private addresses that this needs was built and reviewed for OAuth. A service without TLS 1.3 stays out of reach |
| **Lists and revokes app passwords in the app** | The app's screen for them shows an error that names the page on this server which does it | 1 to 2 KB | Making one should stay on the page: a stolen app password could otherwise make itself a successor |
| **Replaces an older like of the same post**, and the same for reposts, follows and blocks | Two apps, or a like sent again after a lost answer, leave two records, and one undo leaves the other standing | 1.5 to 3 KB if it looks back over the newest hundred or so | It deletes a record the app did not name, so the comparison has to be exact |
| **Reads a picture's type from its first bytes** | A picture uploaded by a script with the wrong type is taken, and the post that uses it is then refused | 0.5 to 1.5 KB | Its names for the types have to be the reference's |
| **Mends a profile picture in the oldest form** when the profile is saved | An account from the network's first months that never changed its picture cannot save its profile here at all | 0.8 to 1.5 KB | Rare. Whether the app still sends the old form should be tried first |
| **Announces an account again** when a relay or an app has an old handle for it | It can be done by switching the account off and on, which followers can see for a moment | 0.3 to 2.5 KB for a command | Only for an account that is active and whose identity names this server |
| **Says how large an upload may be** (in `describeServer`) | An app finds out by being refused | under 0.1 KB | None |
| **Asks its database when asked for its health** | `/xrpc/_health` says all is well as long as the program runs | 0.1 to 0.3 KB | It finds a store that cannot be opened, and not surely a card that is dying |
| **Sends messages to the chat service when the app forgot to say so** | They go to the AppView, which cannot answer. Only small tools forget | under 0.3 KB | None |
| **Takes at most 1,000,000 bytes in one write** | Takes twice that. Bluesky's relay refuses a commit above 2,000,000 bytes, so a very large write could be kept here and never seen elsewhere | nothing: one number | A tool that sends larger batches would be refused, as it is at the reference |
| **Leads a password manager to the page for changing the password** | Nothing at `/.well-known/change-password` | 0.2 KB | None |
| **Has its own names for two errors**, a picture of the wrong type and one of the wrong size | One name stands for both and for a picture that is missing | 0.1 KB | None |

### What they came to

*Since:* all twelve are in the program as of f9eb882, 28 December 2026. In bytes on the static program for 64-bit ARM, each measured as it was added, in three branches that began at the same commit:

| | estimated | measured |
| --- | ---: | ---: |
| any service an app names | 6,000 to 12,000 | 2,432 |
| app passwords listed and revoked in the app | 1,000 to 2,000 | 1,024 |
| one like in the place of an older one | 1,500 to 3,000 | 2,560 |
| a picture's type from its first bytes | 500 to 1,500 | 1,280 |
| a profile picture in the oldest form | 800 to 1,500 | 512 |
| announcing an account again | 300 to 2,500 | 2,176 |
| how large an upload may be | under 100 | 128 |
| asking the database for the health | 100 to 300 | 640 |
| messages that name no service | under 300 | 0 |
| at most 1,000,000 bytes in one write | nothing | 128 less |
| the page for changing the password | 200 | 1,408 less |
| names of its own for two errors | 100 | 384 |

That a feature takes bytes off means that the compiler laid out the rest differently when it came, so the small figures say little. Joined, and with what the reviews had changed, the twelve came to 12,928 bytes, where 11 to 24 KB had been expected. No crate, thread or timer was added. At rest the server is not woken, and what it keeps in memory stayed under its ceilings, which were not raised.

Some of it is not quite as the table above has it:

- An address that was looked up is good for ten minutes and not for an hour. A document that cannot be had again serves for up to a day.
- A service that is slow, or never answers, could have kept others waiting for theirs. So looked-up services have half of the turns, and one person's apps have not all of those. [The server's page](../docs/server.md#services-that-are-looked-up) has the bounds.
- An older like is found among the newest hundred of its kind, and no further back, where the reference finds it however old it is.
- A picture's type is read for the common kinds only. What [differs from the reference](../docs/server.md#what-is-put-right) is written down.
- An account is announced again with a command at the machine, [`solarpds announce`](../docs/identity.md#account-status), and not from a page or an app.

Whether the Bluesky app still sends a profile picture in the oldest form was not tried, nor was any of this with a real app or a real service.

## Useful, and no code needed

- **Handles under the server's own name**, such as `alice.pds.example.com`. The server answers for them already. What is missing is a paragraph in [trying it](../docs/trying-it.md) on the DNS record and the line for the proxy, tried once on a real host.
- **Compressed answers.** The reference sends an export of 6.1 MB as 2.1 MB. The proxy in front can do the same with one line in its file. It has to be tried that the firehose and the answers that Bluesky already compressed go through unharmed, and the sign-in pages should be left out. Compressing inside the program would take 4 to 8 KB, and 32 KB or more of memory for each answer.
- **A log of requests.** The proxy can write one. It wears an SD card and holds other people's addresses, so it is for an hour of looking for a fault.
- **A program to download.** Whoever wants to run this has to build it. A release with the ARM program, a checksum and a signature would matter more to a newcomer than anything in the table above. An automatic updater would wake the machine, so none is proposed.

## Larger, and worth asking about

| What the reference does | Who would notice | About how much | What speaks against it |
| --- | --- | --- | --- |
| **Shows your newest post at once.** Until Bluesky has read it, the server adds it to the timeline, profile and thread that Bluesky sends | Whoever posts and looks straight away while Bluesky lags behind. By memory, the app now waits for a new post by itself, which hides much of it | 12 to 22 KB for profile, timeline and own feed; 20 to 40 KB for all | It follows Bluesky's own formats, which change, and a wrongly mended answer is worse than a late one. Try the real app first, and build it if posts seem to vanish |
| **Changes the handle from the app** | Anyone who does, which is once or twice in the life of an account. Today a command does it, and the refusal names the command | 8 to 20 KB | An app password would be able to change the account's public identity, if only the name |
| **A second step when signing in** | People who fear that their password is copied. The reference sends a code by email; codes from an authenticator app would fit better here | 4 to 8 KB | The password is random and typed on this server's page only. A clock that is wrong after a flat battery would refuse a right code |
| **Remembers the browser**, so that the next app needs one press | People who sign in to many apps | 6 to 20 KB | Something to steal, and a kind of attack that is impossible while no cookie is kept |
| **Switches the account off from a page** | Someone away from home who wants to stop it at once | 1 to 3 KB | Whoever has the password could do it too. Today only commands do what hurts, by choice |
| **Lets the owner choose another AppView or place for reports as the default** | Owners who do not want to depend on Bluesky's | 1 to 3 KB | Most apps name the service themselves, and some permissions name Bluesky's |
| **Gives a contact address** | People and relays with a question | 0.3 to 0.8 KB | An address in public gets spam, so it would have to be a choice |
| **Limits how much one address may ask** | A machine that is asked without a pause | 1 to 2.5 KB, and a few KB of memory | Connections and exports are bounded already, so a flood slows it and does not stop it |

## Better left out

These are for hosts with strangers on them, or they cost more than they bring on a small machine. Several are left out on purpose in the [build plan](../docs/build-plan.md).

| What the reference does | Why not here |
| --- | --- |
| Sign-up over the network, invite codes, a check for robots | 30 to 80 KB, and strangers on a home machine. The owner makes accounts with a command |
| Email: confirming an address, resetting a password, codes for deleting or for a second step | 15 to 35 KB, a mail provider's password on the machine, and a mailbox that becomes a key to the account. The person who would read the mail is the one at the machine |
| Signing in with the main password, or with an email address | Ours is random and is typed on this server's own page only. Apps use OAuth or an app password |
| Deleting the account from an app | It cannot be undone, and without email there is no second proof. A command does it |
| An admin password with thirteen methods | One password on the internet that opens every account. Commands at the machine do the work |
| Taking down an account, a record or a picture | 5 to 12 KB and a check on every read. In a household the person can be asked |
| Pictures in S3 or a like service | 25 to 45 KB and a key to somebody else's service. A disk or a mounted folder does the same |
| Pages in other languages, a logo and colours | 10 to 20 KB for each language, and a wrong word on the page that asks for permission is a security fault |
| TLS 1.2, and sign-in for apps that stray from the atproto rules | About 40 KB for TLS 1.2. No app is known to need it |
| Checking fourteen more kinds of record (Streamplace, standard.site, Grain and others) | 8 to 14 KB, and definitions that go stale refuse good records until the program is updated |
| Looking up strangers' handles and records for people who are not signed in | Little code, but strangers could keep a battery's machine awake |
| `getBlocks` | Anyone may ask, and finding a block by its name means reading the whole table here |
| Counters and traces for a monitoring system, an outside sign-in service, Redis | For hosts with many servers |

## What was thought missing and is there

Spaces, moving in and out, listing missing pictures and importing a repo are all here. The last two are answered only through a door that the owner opens for a day (`solarpds let-in`), where the reference lets in anyone who is signed in. Requests passed on to the AppView have a limit here; at the reference it is there and off by default.

## How far to trust this

The checkers corrected many of the first readers' entries, which is a reason to expect that some mistakes are left. I looked up the main ones in both codes myself: the lookup by DID, the older like, the type of a picture, the health check, the limit in `describeServer` and the app passwords. The costs rest on a comparison with steps that were measured and noted in `budgets.toml`, and on symbol tables of earlier builds. No app was tried against either server for this note.

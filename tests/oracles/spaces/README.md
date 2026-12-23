# spaces

Two servers, A and B, are asked everything there is to ask about spaces: each
by itself, and one about the spaces of the other. Each can be the reference
PDS or Solar PDS. What they say is held against `expected/`, which is what
the reference says to itself.

```sh
tools/compare-spaces.sh                      # Solar as A with the reference as B, then Solar as both
tools/compare-spaces.sh reference solar      # one pair
tools/compare-spaces.sh solar solar --only 'a syncer'
tools/compare-spaces.sh reference reference  # nothing of ours: has the reference changed?
```

A pair takes six to nine minutes, most of it spent waiting: for a notice
that must not come, for a host that is away. `--only` takes part of a
chapter's title and leaves the others out. If no title has it, nothing is
started, the titles are listed, and it ends with 2.

Every chapter is told of A and of B, and one with two servers in it both ways
round, with the host of the space at A and at B. So one pair with Solar PDS in
one place asks it as the host of a guest at the reference, and as the server
of a guest at the reference's space.

While something is being built or mended, run the chapter it is in and no
other: most take a second or two. They are in the order of what they stand
on, so with nothing working yet, begin at the top. A server without any
spaces fails nearly everything within a few minutes, and says for each chapter
at which step.

## What is asked

| chapter | what is in it |
| --- | --- |
| who may ask | all 29 methods, by nobody, by an app password, by a privileged one, by an app without a word of spaces, and by one that may |
| requests that are not, tokens for others, what a browser sees | malformed requests and sessions; service tokens for the methods of spaces; the headers a script in a page depends on |
| writing, reading, writes at once, archives taken in | records and blobs, paging, the log, MACs, archives good and bad |
| spaces, members, what is published, what a host keeps | the methods of an authority, and its archive |
| what an app is given, an account asleep | scopes, each asked for and then tried; a deactivated account |
| credentials, credentials taken back, notices taken, notices sent | tokens, signatures and notices made by hand, one thing wrong with each |
| a personal space, asking to be let in, who wrote | delegation tokens, attestations and policies across two servers |
| a space of members | the published client, `@atproto/lex-space` 0.2.0 and 0.1.3, for a host, a member and a reader with a server each |
| a syncer | registers, is told, renews, lapses, comes back, is shut out, and hears that the space is deleted |
| a managed space | a small managing app, which answers `checkAccess` well, badly and not at all |
| away and back | a server that is down while others write, and a syncer that is down while a space is deleted |
| a night asleep | a host whose machine is off while a member elsewhere goes on writing, and a member's server that falls asleep with something still to say |
| moving | an account with its spaces goes from one server to the other, and those who stayed go on writing |
| simcluster.net | its own client document, scopes and order of requests |

## Reading what it says

```text
DIFFERENT  writing (server a is solar): the same key again
    error: "InvalidRequest" where "RecordAlreadyExists" is expected
```

The last line counts: how many answers are the same, how many are refusals
with the same status and name but other words for a person (`--words` lists
them), how many are different on purpose, and how many are wrong. Any that is
wrong ends the script with 1.

A step the rest of its chapter stands on ends the chapter when it fails, and
the steps after it are counted as "not come to". Start with the first
difference in a chapter.

An answer is written in a normal form (`book.mjs`): `<alice>` for her DID,
`<tid 1>` for the first revision or key in it that was made by a clock,
`<token>` for a token. Record hashes and digests of repos are left as they
are, so both servers must come to the same ones. `--said <folder>` writes all
of them down, a file for each chapter and cast, to be read or compared with
`expected/`.

To find out why a server said something:

- `ORACLE_LOG=<file>` puts the reference's log there, and shows Solar PDS's.
- `ORACLE_SLOW=<seconds>` names every step that takes longer.

## What is different on purpose

`kept.mjs` lists it: the step, what Solar PDS says there, and why. The entry is
held to as well: if the two say the same after all, or Solar PDS says
something else again, that is a fault, and so is an entry no step fits. Put a
difference there only when it is meant, with a reason a reader can judge.

The list was begun on 23 December 2026, before Solar PDS had spaces, from what
was decided about them. Every entry has been seen to be true since, on the same
day, with Solar PDS in the one place, in the other and in both.

Two things are left out of an answer rather than listed. The order in which a
scope says what it says means nothing, and of an answer's headers only what
comes of them is looked at in "what a browser sees", so that a server may send
more of them.

## When the reference changes

Move the pin in `../reference-pds/package.json`, and those here, then run

```sh
tools/compare-spaces.sh reference reference
```

What it calls different is what they changed. When that has been read,
`--keep` writes it down as what is expected. It does so only if both ways
round say the same, since otherwise the normal form lets something through
that changes from run to run.

## How the world is played

Everything runs on this machine, and nothing asks the internet anything.
`scene.mjs` has the names: every server has an https name under `.test`, an
app that proves what it is one under `.internal`, and clients, the reference
and Solar PDS each find through the same map where a name leads. A name that is
not in it leads nowhere, as one nobody has does outside. So no DID document,
client document or endpoint says anything that it would not say outside. The
PLC directory is the reference's.

One Node process holds the reference servers, the clients, the syncers and the
managing app. Solar PDS is a program beside it: `solarpds` for its command
line, and in the place of `solarpds serve` the example
`crates/server/examples/oauth-standin.rs`, which is built of the same parts
but has a stand-in ask the internet for it.

In "a night asleep" the machine under a server is off. Solar PDS is told by
`solarpds wind-down` that it will be, is killed, starts again on its store and
is told by `solarpds wake` that the power is back, as whatever watches the
battery does it. The reference is closed and started again on its folder, in the same
process. Meanwhile its name answers 530, which is what a tunnel answers for a
machine that is off.

Credentials last ten minutes and sessions two hours, so time is moved on:
`Date` in Node, and `clock.c` before the C library for Solar PDS. That moves
the time of day alone. What a server measures by a stopwatch, such as how long
it waits before it tries again, takes as long as it takes.

## What is not asked

- Accounts that are taken down, and the admin password: Solar PDS has neither.
- How many requests are too many. Every chapter comes from a network of its
  own, so that the allowance for one is not used up by another.
- What is different when an account has no key for spaces: every account here
  is made with one.
- Moving from one Solar PDS to another, for which there is no way: `moves.mjs`
  says why, and the chapter says so in a run with Solar PDS in both places.
- Real TLS and real names, which `../reference-oauth` looks at.

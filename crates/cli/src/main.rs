//! Solar PDS: the command line.
//!
//! ```text
//! solarpds import <store> <repo.car> [--did <did>] [--key <multikey>] [--any-revision]
//! solarpds export <store> <did> <out.car>
//! solarpds accounts <store>
//! solarpds record <store> <did> <collection> <record key>
//! solarpds identity <store> <did-document.json> [--handle <handle>] [--any-key]
//! solarpds blobs <store> <did> <file>... [--mime <type>]
//! solarpds create-account <store> <did> [--key <key-file>] [--spaces-key <key-file>]
//! solarpds create-account <store> --handle <handle> --hostname <name> [--plc <url>]
//!                         [--recovery-key <did:key>]... [--any-handle]
//! solarpds create-account <store> --forget <did>
//! solarpds signing-key <store> <did> <key-file> [--any-key]
//! solarpds write <store> <did> create <collection> [<record key>] <record.json>
//! solarpds write <store> <did> update <collection> <record key> <record.json>
//! solarpds write <store> <did> delete <collection> <record key>
//! solarpds serve <store> --hostname <name> [--listen <address:port>] [--crawl <relay>]...
//!                [--service <did#service>=<url>]... [--plc <url>] [--waking]
//!                [--copy-to <folder>]
//! solarpds copy <store> <folder>
//! solarpds request-crawl <relay> --hostname <name>
//! solarpds number-past <store> <event>
//! solarpds renew <store> <did> [--trust-clock]
//! solarpds app-password <store> <did> create <name> [--privileged]
//! solarpds app-password <store> <did> list
//! solarpds app-password <store> <did> revoke <name>
//! solarpds password <store> <did> [--keep-sessions]
//! solarpds password <store> <did> remove
//! solarpds sessions <store> <did> list
//! solarpds sessions <store> <did> revoke <id>
//! solarpds sessions <store> <did> revoke-all
//! solarpds birth-date <store> <did> [<yyyy-mm-dd>|remove]
//! solarpds activate <store> <did> [--without-asking] [--plc <url>]
//! solarpds announce <store> <did> [--plc <url>]
//! solarpds deactivate <store> <did>
//! solarpds delete-account <store> <did> [--still-named-here] [--forget] [--yes] [--plc <url>]
//! solarpds power <store> [awake|thrifty] [--battery <percent>] [--sun <watts>] [--draw <watts>]
//!                [--for <seconds>] [--capacity <watt-hours>] [--zone <+0100>]
//! solarpds power <store> -
//! solarpds owner <store> [<handle or DID> | --nobody]
//! solarpds front-page <store> ['<line>' | --default]
//! solarpds wind-down <store> [--retry-after <seconds>]
//! solarpds wake <store> [--crawl <relay>]... [--hostname <name>] [--trust-clock]
//! solarpds move-in <store> --from <pds url> --handle <handle> --password <password|->
//!                  --hostname <name> [--plc <url>] [--recovery-key <did:key>]... [--token <code>]
//!                  [--leave-missing-blobs] [--replace-posts] [--without-spaces]
//!                  [--leave-space <space>]... [--replace-space <space>]... [--allow-http]
//! solarpds move-out <store> <did> --to <pds url> --password <password|-> [--handle <handle>]
//!                   [--email <email>] [--invite <code>] [--plc <url>] [--replace-posts]
//!                   [--replace-preferences | --leave-preferences] [--without-spaces]
//!                   [--leave-space <space>]... [--replace-space <space>]...
//!                   [--let-go <space>]... [--leave-missing-blobs] [--address-in-did <url>]
//!                   [--allow-http] [--yes]
//! solarpds move-out <store> <did> --close [--forget]
//! solarpds bring-posts <store> <did> --from <pds url> --password <password|-> [--all]
//!                      [--allow-http]
//! solarpds let-in <store> <did or handle> --hostname <name> [--handle <handle>]
//!                 [--recovery-key <did:key>]... [--hours <n>] [--most <GB>]
//!                 [--leave-missing-blobs] [--replace-posts] [--plc <url>] [--new-pass]
//! solarpds let-in <store> <did or handle> --close
//! solarpds let-out <store> <did or handle> --to <pds url> [--address-in-did <url>]
//!                  [--handle <handle>] [--drop-key <did:key>]... [--hours <n>]
//!                  [--leave-missing-blobs] [--plc <url>] [--new-pass] [--code] [--yes]
//! solarpds let-out <store> <did or handle> --code
//! solarpds let-out <store> <did or handle> --close [--forget]
//! solarpds plc check <did> <log.json|->
//! solarpds plc genesis <key-file> --handle <handle> --pds <url>
//!                      [--signing-key <did:key>] [--rotation-key <did:key>]...
//!                      [--spaces-key <key-file>]
//! solarpds plc key <key-file>
//! solarpds plc look <store> [<did>] [--plc <url>]
//! solarpds plc change <store> [<did>] [--hostname <name>] [--handle <handle>]
//!                     [--recovery-key <did:key>]... [--drop-key <did:key>]...
//!                     [--new-keys [--send | --no-copy]] [--without-recovery-key]
//!                     [--key <key-file>] [--yes] [--plc <url>]
//! solarpds plc change <store> [<did>] --close [--forget] [--key <key-file>]
//!                     [--plc <url>]
//! solarpds recover <store> <did> --hostname <name> [--key <key-file>] [--handle <handle>]
//!                  [--repo <file.car>] [--empty-repo] [--blobs <folder>]
//!                  [--recovery-key <did:key>]... [--yes] [--plc <url>]
//! solarpds spaces on <store> <did> [--plc <url>]
//! solarpds spaces list <store> [<did>]
//! solarpds spaces export <store> <did> <space> <out.star>
//! solarpds spaces import <store> <did> <space> <in.star> [--replace]
//! solarpds spaces check <store>
//! solarpds spaces renew <store> [--trust-clock]
//! solarpds help [<command>]
//! ```
//!
//! `import` takes a repo export from any PDS and stores it as a new account,
//! after checking all of it. `--did` and `--key` make it also check who the
//! repo belongs to and that its commit is signed with that key. A repo whose
//! revision is more than a few minutes ahead of this machine's clock is
//! refused, since nothing could be written after it until the clock caught
//! up; `--any-revision` skips that check, for a machine whose clock is wrong.
//!
//! `identity` gives an account its DID document, as the PLC directory or the
//! account's own web server serves it, and with it the account's handle: the
//! first `at://` name the document gives, unless `--handle` says otherwise.
//! The server looks up other people's documents by itself. An account here is
//! given its own, so that what the store has of it never hangs on an answer
//! from outside. The document's `#atproto` key must verify the repo's current
//! commit, which shows the two belong together; `--any-key` skips that, for a
//! key that has since changed.
//!
//! `blobs` takes in the files of blobs the account's records refer to, such
//! as those fetched from its old server with `com.atproto.sync.getBlob`. A
//! file no record refers to yet is kept for an hour for a record about to
//! be written, such as the image of a new post, as the MIME type `--mime`
//! gives or its name suggests (`.jpg`, `.jpeg`, `.png`, `.gif`, `.webp`,
//! `.mp4`). The record must give the blob that MIME type and its size. One
//! that no record takes up is removed after the hour.
//!
//! `create-account` makes an account with an empty repo and a new signing
//! key, or the one in `--key`'s file, which the store keeps, and prints the
//! key's public half for the account's DID document. It makes a second key,
//! or takes the one in `--spaces-key`'s file, which the account's repos in
//! spaces are read with, and prints that as well: the document has to name it
//! as `#atproto_kem`. Given `--handle` and
//! `--hostname` instead of a DID, it makes a new `did:plc` for the account:
//! its first operation names the handle, this server at
//! `https://<hostname>`, the new signing key and the key for spaces, and lists
//! as rotation keys
//! any `--recovery-key`s, the most powerful first, and then the store's own,
//! which signs it. The operation is sent to the PLC directory, `--plc` or
//! `https://plc.directory`, and read back and checked before the account is
//! made with its document. Whoever holds a recovery key can take the account
//! back from this server; with none, only the store's key can move it. The keys
//! and the operation are in the store before anything is sent, so the same
//! command goes on with the same DID after a run that was cut short; `--forget`
//! gives up one that was begun. A handle that leads to somebody already, as
//! other servers see it, is refused before anything is made; `--any-handle`
//! skips that. See docs/identity.md.
//!
//! A store is made readable by its owner alone, and
//! a key is not put in one that others can read. `signing-key` gives the
//! store the key of an imported account, read from a file of 64 hexadecimal
//! digits, with `p256:` in front for a P-256 key, so that it can be written
//! to. If the store has the account's DID document, its `#atproto` key must
//! be this key; `--any-key` skips that. `write` makes one commit. A record
//! is JSON; a new one without a record key gets one made from the clock. An
//! update to the record already there makes no commit.
//!
//! A running server hears of what another process writes through a Unix
//! socket beside the store, `<store>.poke`, and sends it to its firehose
//! subscribers at once. If the socket cannot be made, as when the store's
//! path is too long for one, the events go out the next time each
//! subscriber's client sends anything: a relay pings every 30 seconds.
//!
//! Only `import`, `create-account`, `let-in`, `move-in` and `recover` create a store. The
//! other commands need one that exists.
//!
//! `deactivate` deactivates an account, as when it has moved away: its repo
//! stays, it takes no writes, and its repo is not served; relays are told.
//! `activate` makes it active again, or for the first time, once its DID names
//! the key the store signs with, which it asks for; relays are told it is
//! active, who it is and where its repo stands. `--without-asking` goes by the
//! DID document that the store has.
//!
//! `announce` tells relays the same three things again of an account that is active, for
//! when they have an old handle for it or have missed what it wrote. It asks the
//! directory as `activate` does, and takes over the handle that the DID has now. It refuses
//! an account that is not active here, or whose DID names another key, no server, or
//! another than the one that ran on this store last.
//!
//! `delete-account` takes an account that is not active, and all that is kept of it, out of
//! the store for good. It refuses while a door is open for the account or an operation of
//! its DID is on its way, which `--forget` lets go of; and while the DID names the account
//! here, or nobody can say, unless `--still-named-here`. It shows what goes, and where else
//! that is as far as the store knows, and asks for a yes. A run that was cut off is gone on
//! with by the same command. The PLC directory that is asked is the one that the server on
//! this store went by last, unless `--plc` names one.
//!
//! `accounts` lists the accounts, each with whether it is active and how it stands: an open
//! door, an operation on its way, why nothing can be written to it, and what the server
//! found when it last looked at its DID. After them come DIDs that somebody is let in as,
//! and accounts that were deleted.
//!
//! `move-in` moves an account here from another PDS, in two runs. The
//! first signs in there with the account's password (a full one, not an
//! app password), copies the repo, its blobs and the preferences into the
//! store, the account deactivated and with a new signing key, and asks the
//! other server to email the account a code. The second, given `--token`
//! and the code, checks nothing has been written there since, has the other
//! server sign the PLC operation that names this server at
//! `https://<hostname>`, this store's rotation key after any
//! `--recovery-key`s, and the new signing key; checks it; keeps it and sends it to the
//! PLC directory; and once that has it the account is active here, and is deactivated there.
//! `move-out` moves an account from here to another PDS: it makes the
//! account there with a token signed by the account's key (or signs in, if
//! the account is there already, as when moving back), sends the repo and the
//! blobs it asks for while the account is in use here, then has nothing written to
//! it for as long as it sends what has come since, the preferences and what the account has
//! in spaces. It names what the other server would have the DID say that it does not say
//! now, and signs that with this store's rotation key, whose place the other server's take:
//! the keys above it stay. From then on the account is inactive here, and it is activated
//! there once the directory has the operation.
//!
//! Whatever stops either of them, the same command goes on from there. An operation is in
//! the store before it is sent, and the same one is sent until it is known what became of
//! it. `move-out` with `--close` takes it back, with `--forget` also where the directory
//! takes nothing. An account whose DID is a `did:web` moves when its owner publishes the
//! document that the command prints, and the same command finishes then.
//!
//! A server is asked with TLS, but on this machine or a home network; `--allow-http` is for
//! one that is elsewhere and has none. `move-out` checks that the other server names the
//! address that it was given with `--to`, or the one of `--address-in-did` if it goes by
//! another, and stops if blobs are missing here, unless `--leave-missing-blobs` is given.
//!
//! The repo that is sent takes the place of the one the account may have at the
//! other server from before. If posts or other public records were written there
//! since both had the same, or it cannot be told whether they were, `move-out`
//! stops before it changes anything and names them. `bring-posts` fetches here what
//! was written there, into an account that is active here; what was deleted there, or
//! changed at both, it names and leaves. Where nothing is known of that server, it
//! brings what is only there with `--all` alone, since that may have been deleted
//! here. `--replace-posts` moves without looking. The preferences go along if they were
//! changed here and not there, and stay if it is the other way round; changed at both,
//! they are asked about, and `--replace-preferences` or `--leave-preferences` answers.
//! `move-in` stops if the repo here is newer than the one there, which
//! `--replace-posts` has it replace all the same.
//!
//! `let-in` and `let-out` have the running server do the same with a tool of others,
//! over the network: with goat, PDS MOOver, or the `move-out` of another Solar PDS. Each
//! opens a door for one account, one way and a time, 24 hours unless `--hours` says
//! otherwise and seven days at most, and prints a pass that opens it, once. Until then
//! nobody can have the server do any of it, whatever they are signed in with. The same
//! command on a door that is open changes what is named, `--new-pass` makes another
//! pass, and `--close` closes it. If a tool was given an operation at a door out by
//! then, `--close` has the directory take another in its place, and with `--forget` as
//! well it is let go of where that cannot be had: whoever has it can still send it.
//! `let-in` needs no account here yet. `let-out` needs a rotation key in the DID that is
//! the owner's own and stands above this server's, since whoever has the pass and the
//! code that `--code` prints has the account; from the first time that somebody signs in
//! with the pass, nothing can be written to the account until it has gone or the door is
//! closed. It takes nothing along of what the account has in spaces, as `move-out` does.
//!
//! What the account has in spaces moves with it both ways: the policy and the
//! members of those that are its own, its repo in each, and the blobs those
//! name. If some of it cannot be brought, the move stops before anything is
//! final, and names it. `--without-spaces` leaves all of it where it is. A
//! server from before spaces has none, and cannot be given any. `move-in` gives
//! the account a key of its own here for what it writes in spaces, in the place
//! of the old server's. If the server it goes to has something of one of its
//! spaces from before, and that and what the other has have both been changed
//! since they were the same, either command changes neither and names the space.
//! `--replace-space` then has what the server that it leaves has take the place
//! of what the other has, also where that is nothing, and `--leave-space` leaves
//! that one space as it is at both. `move-out` lets go here of the account's own
//! spaces once the new server has them, and of one that it does not have only if
//! `--let-go` names it. What the account wrote stays in the store all the same,
//! where nobody is served it.
//!
//! `plc check` checks a `did:plc`'s operations, as the PLC directory's
//! `https://plc.directory/<did>/log` gives them, from a file or standard
//! input: each signed by a rotation key of the one before, the first hashing
//! to the DID. It prints the DID document the last one makes. `plc genesis`
//! makes and signs a new DID's first operation with the key in a key file,
//! read as `signing-key` reads one, and prints the DID and the operation. It
//! sends nothing: the operation goes to the directory as a POST to
//! `https://plc.directory/<did>`. Its rotation keys are the `--rotation-key`s
//! given, most powerful first, then the signing file's; the repo's key is
//! `--signing-key`, or the file's. `--spaces-key` has it name a key for spaces
//! as well, the one in that file, which is made if it is not there. Give the
//! same file to `create-account`.
//!
//! `plc key` makes a rotation key for whoever has an account: the secret half goes to a
//! new file, and the public half, which `--recovery-key` takes, is printed, as it is again
//! for a file that has one. `plc look`
//! shows what a DID says of an account here, whose each of its rotation keys is as far as
//! the store knows, and what was done with it lately and can still be undone. It changes
//! nothing. `plc change` changes the DID of one account here, or of all: to another name
//! of this server, to another handle, and to other rotation keys. `--new-keys` is for a
//! store of which somebody else may have a copy. It makes new keys and sends nothing, so
//! that the store can be copied first, and with `--send` puts them in the place of the old
//! ones. `--close` takes back what is on its way.
//!
//! `recover` has an account here that is somewhere else by its DID, with a rotation key of
//! its owner's: from a server that is no more, or from somebody who took it. It undoes what
//! was done with the DID as far as a key that ranks high enough can within 72 hours, takes
//! the repo from a file and what is in `--blobs`, and makes the account active. On a
//! machine that has no store yet it makes one.
//!
//! `spaces` is about spaces, where apps keep what is not public. `spaces on`
//! switches them on for an account that was made without: it makes the key that
//! others read the account's repos in spaces with, has the account's `did:plc`
//! name it, and keeps the new DID document. It changes nothing else of the DID,
//! nothing at all if it has been done, and nothing for an account whose DID says
//! that it lives on another server. Where this server cannot change the DID, as
//! that of a `did:web`, it prints what its owner has to publish.
//!
//! `spaces list` shows each account, or one, with the spaces it has written in
//! or is the authority of, and who has still to be told of what. `spaces export`
//! writes what one account has in one space to a file, which only the file's
//! owner can read, and `spaces import` takes such a file in; what is there
//! already it replaces only if `--replace` says so. `spaces check` works out
//! again everything that is kept beside the records and says what does not
//! agree. It ends with 0 if everything is whole, 1 if anything is damaged, and
//! 2 if nothing is and blobs are missing. `spaces renew` is for a store that has
//! been put back from a copy. What had been written since the copy was made may
//! have been read by others, who from then on take nothing older. It gives
//! everything in spaces a new revision by the clock, which has to be right, and
//! does so once `--trust-clock` says that somebody has looked at it.
//!
//! `app-password` makes, lists and revokes the passwords an account signs
//! in to apps with, such as the Bluesky app. A new one is printed once and
//! never again. `--privileged` lets it do what only the account's owner
//! should, such as reading direct messages. Revoking one signs out every
//! session opened with it.
//!
//! `password` makes the account's password, in place of the one before, and
//! prints it once and never again. It is for this server's own pages, and
//! nothing else takes it: the one that approves an app which signs in
//! without asking for a password, and the one that shows the apps approved.
//! Whoever has it can approve any app, so making a new one, or taking it
//! away with `remove`, signs out every app approved before;
//! `--keep-sessions` leaves them signed in. `sessions` lists the apps signed
//! in that way, each with its id, the address that names it, when it signed
//! in and was last refreshed, and the permissions it asked for, and signs
//! out one of them or all. App passwords and what they sign in are apart
//! from both. After putting back an older copy of a store, make a new
//! password: the copy has the one from then, and the apps signed in then.
//!
//! `birth-date` keeps the birth date of whoever has the account, or takes it
//! out with `remove`, and shows what is kept if it is given neither. No app can
//! set it here, since none is signed in with the account's main password. Apps
//! are told only whether they are 13, 16 and 18 or older, which the server works
//! out each time.
//!
//! `power` keeps what is read of a battery and a panel, for something that runs it
//! every few minutes. The watts are the mean since the reading before, or over `--for`
//! seconds. What a reading leaves out is not known, but for what the battery holds and
//! how far the clock on the wall is from UTC, which stay as they were last given. With `-`
//! it takes the same flags from standard input, no state, nothing else, and no more than
//! one reading a minute, and says nothing if all is well: for something that may tell how
//! the battery is and no more. With nothing to keep or set it shows how things are.
//! Nothing acts on a reading. See docs/power.md.
//!
//! `owner` names the account whose pages show those figures and how the box is, or with
//! `--nobody` takes the name off. Nobody has them until then, but for how full the battery
//! is, which everybody is told.
//!
//! `front-page` puts a line of up to 300 characters under the server's name on its front
//! page, in the place of the usual one, which `--default` brings back. A running server shows
//! it from the next page on. Alone it says what stands there.
//!
//! `request-crawl` asks a relay, by its host name, to read this server's
//! firehose: one HTTPS request, after which the relay keeps coming back of
//! its own accord. `--hostname` is this server's name, as with `serve`.
//! After a longer break it does not, and has to be asked again. `serve
//! --crawl <relay>` sees to that: it asks each relay named once it is
//! listening, and again when something has been written, though not within
//! twenty minutes of an ask that went well, and once more twenty minutes after
//! that. One that cannot be asked or says no is asked again after a minute,
//! then ten, then every hour until it says yes, and sooner when something is
//! written. While writes are closed nothing is asked. It says on standard
//! error when a relay was asked the first time or after a failure, and the
//! failures, though not each time the same.
//!
//! `number-past` has the next event on the firehose numbered past `<event>`. It
//! is for a relay that has read an event of that number here, while the clock
//! was ahead, and is turned away since the store is a new one or was put back
//! from a copy: the line in the server's log about it has the number. The relay
//! reads on from there once it is asked again. Numbers only go up, so there is
//! no way back, and it is for nobody but a relay that one has asked. It may be
//! run while the server runs.
//!
//! `renew` is for an account that was written to while the clock was ahead. The
//! revisions of its repo go on from there, and relays refuse them until that
//! time has come. It gives the repo one by the clock, which has to be right by
//! then, and tells the relays to read the repo as it is. It changes nothing if
//! the revision is not ahead, and may be run while the server runs. `serve` says
//! so at its start if an account needs it.
//!
//! `serve` answers HTTP requests for what is in the store until it is
//! stopped. It speaks plain HTTP and expects something in front of it to
//! provide HTTPS, so it listens on this machine only unless told otherwise:
//! `127.0.0.1:2583`. `--hostname` is the name the outside world reaches it
//! by. Its first line of output is the address it is listening on.
//!
//! Requests from the Bluesky app for the AppView, its chat service and its
//! moderation service are passed on to them, as the account. `--service`
//! gives another service's address, or another address for one of those,
//! by the name clients give it: `did:web:api.bsky.app#bsky_appview=https://
//! api.bsky.app` is what is used when nothing is said. Any other service is
//! looked up in the document of its DID.
//!
//! Who somebody elsewhere is, the server reads in the PLC directory: for spaces, for
//! the services that apps name, and for the lists of permissions they name. `--plc`
//! gives another than `https://plc.directory`, as for trying things out: an `https://`
//! address, or `http://` on this machine only. What strangers name is asked for at
//! public addresses alone, whatever is said here.
//!
//! What nobody could take back is shown first, and asked about: by `delete-account`, by
//! `move-out` where no key of the owner's ranks above the store's, and by `recover` and `plc
//! change` where a key or a repo goes. So is what somebody else did with a DID before `plc
//! change`, `move-out` or `let-out` go on top of it. `--yes` gives the answer beforehand, for a
//! script.
//!
//! With `SOLARPDS_PEAK_MEMORY` set in the environment, each command ends by
//! printing the most memory the process had resident at once and how many
//! bytes it sent to storage.
//!
//! `SOLARPDS_CACHE_KIB` sets how much memory the store may use to cache
//! pages, in KiB. The default is 2048. It is here for measuring how small
//! the store can run; it will move into the server's settings.

mod accounts;
mod activating;
mod birth_date;
mod copying;
mod creating;
mod deleting;
mod front_page;
mod letting;
mod moving;
mod number_past;
mod owner;
mod plc;
mod power;
mod recovering;
mod renew;
mod settling;
mod spaces;
mod usage;

use solarpds_drisl::{Value, from_json};
use solarpds_repo::token::{base64url, from_base64url};
use solarpds_repo::{Commit, Curve, PublicKey, SigningKey, atproto_key, check_data};
use solarpds_server::{App, Config, Crawl, Failed, Limits};
use solarpds_store::{Account, BlobAdded, ImportOptions, RecordWrite, SessionId, Store};
use solarpds_syntax::{Handle, Tid};
use std::fs::File;
use std::io::{BufWriter, ErrorKind, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const USAGE: &str = "usage:
  solarpds import <store> <repo.car> [--did <did>] [--key <multikey>] [--any-revision]
  solarpds export <store> <did> <out.car>
  solarpds accounts <store>
  solarpds record <store> <did> <collection> <record key>
  solarpds identity <store> <did-document.json> [--handle <handle>] [--any-key]
  solarpds blobs <store> <did> <file>... [--mime <type>]
  solarpds create-account <store> <did> [--key <key-file>] [--spaces-key <key-file>]
  solarpds create-account <store> --handle <handle> --hostname <name> [--plc <url>]
                          [--recovery-key <did:key>]... [--any-handle]
  solarpds create-account <store> --forget <did>
  solarpds signing-key <store> <did> <key-file> [--any-key]
  solarpds write <store> <did> create <collection> [<record key>] <record.json>
  solarpds write <store> <did> update <collection> <record key> <record.json>
  solarpds write <store> <did> delete <collection> <record key>
  solarpds serve <store> --hostname <name> [--listen <address:port>] [--crawl <relay>]...
                 [--service <did#service>=<url>]... [--plc <url>] [--waking]
                 [--copy-to <folder>]
  solarpds copy <store> <folder>
  solarpds request-crawl <relay> --hostname <name>
  solarpds number-past <store> <event>
  solarpds renew <store> <did> [--trust-clock]
  solarpds app-password <store> <did> create <name> [--privileged]
  solarpds app-password <store> <did> list
  solarpds app-password <store> <did> revoke <name>
  solarpds password <store> <did> [--keep-sessions]
  solarpds password <store> <did> remove
  solarpds sessions <store> <did> list
  solarpds sessions <store> <did> revoke <id>
  solarpds sessions <store> <did> revoke-all
  solarpds birth-date <store> <did> [<yyyy-mm-dd>|remove]
  solarpds activate <store> <did> [--without-asking] [--plc <url>]
  solarpds announce <store> <did> [--plc <url>]
  solarpds deactivate <store> <did>
  solarpds delete-account <store> <did> [--still-named-here] [--forget] [--yes] [--plc <url>]
  solarpds power <store> [awake|thrifty] [--battery <percent>] [--sun <watts>] [--draw <watts>]
                 [--for <seconds>] [--capacity <watt-hours>] [--zone <+0100>]
  solarpds power <store> -
  solarpds owner <store> [<handle or DID> | --nobody]
  solarpds front-page <store> ['<line>' | --default]
  solarpds wind-down <store> [--retry-after <seconds>]
  solarpds wake <store> [--crawl <relay>]... [--hostname <name>] [--trust-clock]
  solarpds move-in <store> --from <pds url> --handle <handle> --password <password|->
                   --hostname <name> [--plc <url>] [--recovery-key <did:key>]... [--token <code>]
                   [--leave-missing-blobs] [--replace-posts] [--without-spaces]
                   [--leave-space <space>]... [--replace-space <space>]... [--allow-http]
  solarpds move-out <store> <did> --to <pds url> --password <password|-> [--handle <handle>]
                    [--email <email>] [--invite <code>] [--plc <url>] [--replace-posts]
                    [--replace-preferences | --leave-preferences] [--without-spaces]
                    [--leave-space <space>]... [--replace-space <space>]...
                    [--let-go <space>]... [--leave-missing-blobs] [--address-in-did <url>]
                    [--allow-http] [--yes]
  solarpds move-out <store> <did> --close [--forget]
  solarpds bring-posts <store> <did> --from <pds url> --password <password|-> [--all]
                       [--allow-http]
  solarpds let-in <store> <did or handle> --hostname <name> [--handle <handle>]
                  [--recovery-key <did:key>]... [--hours <n>] [--most <GB>]
                  [--leave-missing-blobs] [--replace-posts] [--plc <url>] [--new-pass]
  solarpds let-in <store> <did or handle> --close
  solarpds let-out <store> <did or handle> --to <pds url> [--address-in-did <url>]
                   [--handle <handle>] [--drop-key <did:key>]... [--hours <n>]
                   [--leave-missing-blobs] [--plc <url>] [--new-pass] [--code] [--yes]
  solarpds let-out <store> <did or handle> --code
  solarpds let-out <store> <did or handle> --close [--forget]
  solarpds plc check <did> <log.json|->
  solarpds plc genesis <key-file> --handle <handle> --pds <url>
                       [--signing-key <did:key>] [--rotation-key <did:key>]...
                       [--spaces-key <key-file>]
  solarpds plc key <key-file>
  solarpds plc look <store> [<did>] [--plc <url>]
  solarpds plc change <store> [<did>] [--hostname <name>] [--handle <handle>]
                      [--recovery-key <did:key>]... [--drop-key <did:key>]...
                      [--new-keys [--send | --no-copy]] [--without-recovery-key]
                      [--key <key-file>] [--yes] [--plc <url>]
  solarpds plc change <store> [<did>] --close [--forget] [--key <key-file>]
                      [--plc <url>]
  solarpds recover <store> <did> --hostname <name> [--key <key-file>] [--handle <handle>]
                   [--repo <file.car>] [--empty-repo] [--blobs <folder>]
                   [--recovery-key <did:key>]... [--yes] [--plc <url>]
  solarpds spaces on <store> <did> [--plc <url>]
  solarpds spaces list <store> [<did>]
  solarpds spaces export <store> <did> <space> <out.star>
  solarpds spaces import <store> <did> <space> <in.star> [--replace]
  solarpds spaces check <store>
  solarpds spaces renew <store> [--trust-clock]
  solarpds help [<command>]";

/// The largest record `write` takes, as JSON.
const MAX_RECORD_JSON: u64 = 2 * 1024 * 1024;

/// The largest DID document taken. Real ones are a kilobyte or two.
const MAX_DID_DOC: u64 = 64 * 1024;

/// How far ahead of this machine's clock a repo's revision may be.
const CLOCK_LEEWAY_MICROS: u64 = 5 * 60 * 1_000_000;

/// Opens a store, creating it if `create` allows, and applies the settings
/// taken from the environment.
fn open(path: &str, create: bool) -> Result<Store, String> {
    let path = Path::new(path);
    with_cache(if create {
        Store::open(path)
    } else {
        Store::open_existing(path)
    })
}

/// A store that a command has open to end or take away something. On a full disk it may
/// use the room that the server has kept for that, and says at its end, however that is,
/// that it did.
struct ToEnd(Store);

/// Opens the store for such a command.
fn open_to_end(path: &str) -> Result<ToEnd, String> {
    with_cache(Store::open_to_end(Path::new(path))).map(ToEnd)
}

impl std::ops::Deref for ToEnd {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.0
    }
}

impl Drop for ToEnd {
    fn drop(&mut self) {
        if let Some(left) = self.spare_left() {
            println!(
                "the disk is full. Of the {} MiB in {}.spare that are kept free for this {} are \
                 left. See what fills it and make room. If more than one app may be at it, \
                 `solarpds wind-down` closes writes for all of them. The server keeps as much \
                 free again when it is next started",
                solarpds_store::SPARE_BYTES >> 20,
                self.path().display(),
                left >> 20
            );
        }
    }
}

/// A store that has just been opened, with the cache that was asked for.
fn with_cache(opened: Result<Store, solarpds_store::Error>) -> Result<Store, String> {
    let mut store = opened.map_err(|e| e.to_string())?;
    if let Some(value) = std::env::var_os("SOLARPDS_CACHE_KIB") {
        let kib = value
            .to_str()
            .and_then(|v| v.parse::<u32>().ok())
            .ok_or("SOLARPDS_CACHE_KIB must be a whole number of KiB")?;
        store.set_cache_kib(kib).map_err(|e| e.to_string())?;
    }
    Ok(store)
}

fn import(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut did, mut key, mut any_revision) = (None, None, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--did" => did = Some(rest.next().ok_or("--did needs a value")?.as_str()),
            "--key" => key = Some(rest.next().ok_or("--key needs a value")?.as_str()),
            "--any-revision" => any_revision = true,
            _ => plain.push(arg.as_str()),
        }
    }
    let [store, car] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let key = match key {
        Some(k) => Some(
            match k.strip_prefix("did:key:") {
                Some(_) => PublicKey::from_did_key(k),
                None => PublicKey::from_multikey(k),
            }
            .map_err(|e| format!("--key: {e}"))?,
        ),
        None => None,
    };
    let latest_rev_micros = if any_revision {
        None
    } else {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "this machine's clock is set before 1970")?;
        Some(
            u64::try_from(now.as_micros())
                .unwrap_or(u64::MAX)
                .saturating_add(CLOCK_LEEWAY_MICROS),
        )
    };
    // Open the input first: a mistyped file name should not create a store.
    let mut input = File::open(car).map_err(|e| format!("{car}: {e}"))?;
    let mut store = open(store, true)?;
    let options = ImportOptions {
        expect_did: did,
        key: key.as_ref(),
        keys_before: &[],
        latest_rev_micros,
        deactivated: false,
    };
    let report = store
        .import_repo(&mut input, &options)
        .map_err(|e| match e {
            solarpds_store::ImportError::RevOutOfRange if !any_revision => format!(
                "{e}. The repo's revision is ahead of this machine's clock; \
             check the clock, or pass --any-revision"
            ),
            other => format!("{car}: {other}"),
        })?;
    println!(
        "imported {}: {} records, {} tree nodes, revision {}",
        report.account.did, report.records, report.nodes, report.account.rev
    );
    if report.unused_blocks > 0 {
        println!(
            "dropped at least {} blocks that are not part of the repo",
            report.unused_blocks
        );
    }
    if report.records_without_type > 0 {
        println!("{} records have no $type", report.records_without_type);
    }
    if key.is_none() {
        println!("the commit's signature was not checked (no --key)");
    }
    println!(
        "the account is active here from now on: a server that runs with this store serves it, \
         whatever its DID names"
    );
    Ok(())
}

fn export(args: &[String]) -> Result<(), String> {
    let [store, did, out] = args else {
        return Err(USAGE.into());
    };
    let store = open(store, false)?;
    account_of(&store, did)?;
    // Write beside the target and move it into place at the end, so a failed
    // export never leaves half a file, and never empties a file that was
    // already there.
    let target = PathBuf::from(out);
    let mut partial = target.clone().into_os_string();
    partial.push(format!(".partial-{}", std::process::id()));
    let partial = PathBuf::from(partial);
    let file = File::create_new(&partial).map_err(|e| {
        let whose = match e.kind() {
            ErrorKind::PermissionDenied => {
                ". It has to be in a folder that the user can write to whom this runs as"
            }
            _ => "",
        };
        format!("{}: {e}{whose}", partial.display())
    })?;
    let written = (|| {
        let mut writer = BufWriter::new(file);
        let report = store
            .export_repo(did, &mut writer)
            .map_err(|e| e.to_string())?;
        let file = writer.into_inner().map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        Ok::<_, String>(report)
    })();
    let report = match written {
        Ok(report) => report,
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            return Err(format!("{out}: {e}"));
        }
    };
    if let Err(e) = std::fs::rename(&partial, &target) {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("{out}: {e}"));
    }
    println!(
        "exported {did}: {} records, {} tree nodes, {} bytes",
        report.records, report.nodes, report.bytes
    );
    Ok(())
}

/// Prints one record the way `com.atproto.repo.getRecord` answers.
fn record(args: &[String]) -> Result<(), String> {
    let [store, did, collection, rkey] = args else {
        return Err(USAGE.into());
    };
    let store = open(store, false)?;
    let account = account_of(&store, did)?;
    let record = store
        .record(&account, collection, rkey)
        .map_err(|e| e.to_string())?
        .ok_or("no such record")?;
    // The DID, collection and record key have a syntax that needs no
    // escaping in JSON, and the store only holds ones that passed it.
    let mut out = format!(
        "{{\"uri\":\"at://{did}/{collection}/{rkey}\",\"cid\":\"{}\",\"value\":",
        record.cid
    )
    .into_bytes();
    solarpds_drisl::to_json(&record.bytes, &mut out).map_err(|e| e.to_string())?;
    out.extend_from_slice(b"}\n");
    std::io::stdout().write_all(&out).map_err(|e| e.to_string())
}

/// Gives an account its DID document and handle.
fn identity(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut handle, mut any_key) = (None, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--handle" => handle = Some(rest.next().ok_or("--handle needs a value")?.as_str()),
            "--any-key" => any_key = true,
            _ => plain.push(arg.as_str()),
        }
    }
    let [store, file] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let mut json = Vec::new();
    File::open(file)
        .and_then(|f| f.take(MAX_DID_DOC + 1).read_to_end(&mut json))
        .map_err(|e| format!("{file}: {e}"))?;
    if json.len() as u64 > MAX_DID_DOC {
        return Err(format!("{file}: larger than {MAX_DID_DOC} bytes"));
    }
    let doc = from_json(&json).map_err(|e| format!("{file}: {e}"))?;
    let Some(Value::Text(did)) = doc.get("id") else {
        return Err(format!("{file}: a DID document needs an id"));
    };
    let store = open(store, false)?;
    let account = account_of(&store, did)?;

    let given = match doc.get("alsoKnownAs") {
        Some(Value::Array(names)) => names.iter().find_map(|name| match name {
            Value::Text(text) => text.strip_prefix("at://"),
            _ => None,
        }),
        _ => None,
    };
    let handle = handle.or(given);
    if let Some(handle) = handle
        && Handle::new(handle).is_err()
    {
        return Err(format!("{handle:?} is not a valid handle"));
    }
    if !any_key {
        let key = atproto_key(&doc).ok_or(
            "the document gives no #atproto key this server can read; --any-key skips this check",
        )?;
        let commit = store
            .commit_bytes(&account)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Commit::decode(&bytes).map_err(|e| e.to_string()))?;
        commit.verify(&key).map_err(|_| {
            "the document's #atproto key does not verify the repo's current commit; \
             --any-key skips this check"
                .to_owned()
        })?;
    }
    let mut bytes = Vec::new();
    if !doc.encode(&mut bytes) {
        return Err(format!(
            "{file}: the document holds a link that is not a CID"
        ));
    }
    store
        .set_identity(did, handle, &bytes, now_micros()?)
        .map_err(|e| e.to_string())?;
    match handle {
        Some(handle) => println!("{did} is {}", handle.to_ascii_lowercase()),
        None => println!("{did} has a document and no handle"),
    }
    if handle.is_some() && handle != given {
        println!(
            "the document does not give that handle, so describeRepo will say it is not correct"
        );
    }
    if store.spaces_on(&account).map_err(|e| e.to_string())? {
        println!("its spaces are on");
    } else {
        println!(
            "its spaces are not on: `solarpds spaces on` does what is missing, or says what the \
             document has to name"
        );
    }
    Ok(())
}

/// The MIME type a file's name suggests, for the kinds of blob records
/// usually refer to.
fn mime_from_name(file: &Path) -> Option<&'static str> {
    let extension = file.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        _ => return None,
    })
}

/// Takes in a file for an account as a blob of this kind, or of the one that its name or what
/// is in it says.
fn add_file(
    store: &Store,
    account: &Account,
    file: &Path,
    mime: Option<&str>,
) -> Result<BlobAdded, String> {
    let mut input = File::open(file).map_err(|e| e.to_string())?;
    let added = match mime.or_else(|| mime_from_name(file)) {
        Some(mime) => store.upload_blob(account, &mut input, mime, now_micros()?),
        None => store.add_blob(account, &mut input),
    };
    added.map_err(|e| e.to_string())
}

/// Takes in blob files for an account.
fn blobs(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut mime = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--mime" => mime = Some(rest.next().ok_or("--mime needs a value")?.as_str()),
            // A file that is called so has `./` before it.
            flag if flag.starts_with("--") => return Err(USAGE.into()),
            _ => plain.push(arg.as_str()),
        }
    }
    let [store, did, files @ ..] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    if files.is_empty() {
        return Err(USAGE.into());
    }
    let store = open(store, false)?;
    let account = account_of(&store, did)?;
    let mut failed = 0;
    for file in files {
        match add_file(&store, &account, Path::new(file), mime) {
            Ok(BlobAdded::Added(info)) => {
                let referred = store
                    .blob_needed(&account, &info.cid)
                    .map_err(|e| e.to_string())?;
                let note = if referred {
                    ""
                } else {
                    ", kept for an hour for a record to refer to"
                };
                println!(
                    "{file}: added {} ({}, {} bytes){note}",
                    info.cid, info.mime, info.size
                );
            }
            Ok(BlobAdded::AlreadyHere(info)) => println!("{file}: {} was already here", info.cid),
            Err(e) => {
                failed += 1;
                eprintln!("solarpds: {file}: {e}");
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} of {} files were not taken", files.len()));
    }
    Ok(())
}

fn now_micros() -> Result<u64, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "this machine's clock is set before 1970")?;
    Ok(u64::try_from(now.as_micros()).unwrap_or(u64::MAX))
}

/// A new key: 32 bytes from the operating system's own source of randomness;
/// a value that is not a valid key is drawn again.
fn draw_key<T>(key: impl Fn(&[u8; 32]) -> Option<T>) -> Result<T, String> {
    (0..8)
        .find_map(|_| key(&solarpds_store::random().ok()?))
        .ok_or_else(|| "no key could be made: the system gives no random bytes".into())
}

/// A new secp256k1 key to sign a repo with.
fn new_signing_key() -> Result<SigningKey, String> {
    draw_key(|secret| SigningKey::from_bytes(Curve::K256, secret).ok())
}

/// A new P-256 key for an account's `#atproto_kem`, which its repos in spaces
/// are read with: the secret half, and the public one for its DID document.
/// Never the key its repo is signed with: the two are used in different ways,
/// and one must not weaken the other.
fn new_kem_key() -> Result<([u8; 32], PublicKey), String> {
    draw_key(|secret| {
        let key = SigningKey::from_bytes(Curve::P256, secret).ok()?;
        Some((*secret, key.public()))
    })
}

/// Makes an account with an empty repo and a new key: for the DID that is given, or
/// with a new one for a handle.
fn create_account(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--handle" || a == "--forget") {
        return creating::create(args);
    }
    let mut plain = Vec::new();
    let (mut key, mut spaces_key) = (None, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--key" => key = Some(rest.next().ok_or("--key needs a key file")?),
            "--spaces-key" => {
                spaces_key = Some(rest.next().ok_or("--spaces-key needs a key file")?);
            }
            _ => plain.push(arg.as_str()),
        }
    }
    let [store, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let key = match key {
        Some(file) => plc::read_key_file(file)?,
        None => new_signing_key()?,
    };
    let (kem, kem_public) = match spaces_key {
        Some(file) => read_spaces_key(file)?,
        None => new_kem_key()?,
    };
    if kem_public == key.public() {
        return Err(SAME_KEY.into());
    }
    let store = open(store, true)?;
    let made = store
        .create_account_with_kem(did, &key, &kem, now_micros()?)
        .map_err(|e| e.to_string())?;
    println!("created {did}, revision {}", made.rev);
    println!("signing key did:key:{}", key.public().to_multikey());
    println!("key for spaces {}", kem_public.to_did_key());
    println!(
        "its DID document has to name the first as #atproto, and the second as #atproto_kem for \
         its spaces to be on; give the store the document with `solarpds identity`"
    );
    owner::name_first(&store, did);
    Ok(())
}

/// What is said of one key given for two uses.
const SAME_KEY: &str = "the key for spaces has to be another than the one that signs: the two are \
                        used in different ways, and one must not weaken the other";

/// Reads the key an account's repos in spaces are read with from a key file:
/// its secret half, and the public one for the DID document.
fn read_spaces_key(file: &str) -> Result<([u8; 32], PublicKey), String> {
    let key = plc::read_key_file(file)?;
    if key.curve() != Curve::P256 {
        return Err(format!(
            "{file}: a key for spaces is a P-256 key: p256: and 64 hexadecimal digits"
        ));
    }
    Ok((key.to_bytes(), key.public()))
}

/// The same, making the key and the file if there is no such file. Only its
/// owner can read it, and it is on the disk before anything names the key.
fn read_or_make_spaces_key(file: &str) -> Result<([u8; 32], PublicKey), String> {
    let (secret, public) = new_kem_key()?;
    let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
    match plc::new_secret_file(file, &format!("p256:{hex}")) {
        Ok(()) => Ok((secret, public)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read_spaces_key(file),
        Err(e) => Err(format!("{file}: {e}")),
    }
}

/// The `deactivate` command.
fn deactivate(args: &[String]) -> Result<(), String> {
    let [path, did] = args else {
        return Err(USAGE.into());
    };
    let store = open_to_end(path)?;
    account_of(&store, did)?;
    store
        .deactivate(did, now_micros()?)
        .map_err(|e| e.to_string())?;
    println!("{did} is deactivated: its repo stays, and takes no writes");
    Ok(())
}

/// Gives the store the signing key of an account it holds.
fn signing_key(args: &[String]) -> Result<(), String> {
    let any_key = args.iter().any(|a| a == "--any-key");
    let plain: Vec<&String> = args.iter().filter(|a| *a != "--any-key").collect();
    let [store, did, file] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let key = plc::read_key_file(file)?;
    let store = open(store, false)?;
    let account = account_of(&store, did)?;
    if !any_key && let Some(doc) = store.did_doc(&account).map_err(|e| e.to_string())? {
        let named = Value::decode(&doc)
            .ok()
            .and_then(|doc| atproto_key(&doc))
            .map(|key| key.to_multikey());
        let this = key.public().to_multikey();
        if named.as_ref().is_some_and(|named| *named != this) {
            return Err(format!(
                "the account's DID document names did:key:{}, and this key is did:key:{this}; \
                 relays would refuse what it signs. Change the document first, or --any-key \
                 skips this check",
                named.unwrap_or_default()
            ));
        }
    }
    store
        .set_signing_key(did, &key)
        .map_err(|e| e.to_string())?;
    println!(
        "{did} is signed with did:key:{}",
        key.public().to_multikey()
    );
    Ok(())
}

/// Reads a record from a JSON file, as the data model requires of anything
/// a client writes.
fn read_record(file: &str) -> Result<Vec<u8>, String> {
    let mut json = Vec::new();
    File::open(file)
        .and_then(|f| f.take(MAX_RECORD_JSON + 1).read_to_end(&mut json))
        .map_err(|e| format!("{file}: {e}"))?;
    if json.len() as u64 > MAX_RECORD_JSON {
        return Err(format!("{file}: larger than {MAX_RECORD_JSON} bytes"));
    }
    let value = from_json(&json).map_err(|e| format!("{file}: {e}"))?;
    check_data(&value).map_err(|e| format!("{file}: {e}"))?;
    let mut bytes = Vec::new();
    if !value.encode(&mut bytes) {
        return Err(format!("{file}: a link that is not a CID"));
    }
    Ok(bytes)
}

/// Makes one commit.
fn write(args: &[String]) -> Result<(), String> {
    let now = now_micros()?;
    let rkey_now = Tid::next(None, now, 0)
        .ok_or("the clock is out of range")?
        .to_string();
    let (store, did, write, record) = match args {
        [store, did, action, collection, rkey, file]
            if action == "create" || action == "update" =>
        {
            (
                store,
                did,
                (action.as_str(), collection, rkey.as_str()),
                Some(read_record(file)?),
            )
        }
        [store, did, action, collection, file] if action == "create" => (
            store,
            did,
            (action.as_str(), collection, rkey_now.as_str()),
            Some(read_record(file)?),
        ),
        [store, did, action, collection, rkey] if action == "delete" => (
            store,
            did,
            (action.as_str(), collection, rkey.as_str()),
            None,
        ),
        _ => return Err(USAGE.into()),
    };
    let (action, collection, rkey) = write;
    let one = match (action, record.as_deref()) {
        ("create", Some(record)) => RecordWrite::Create {
            collection,
            rkey,
            record,
        },
        ("update", Some(record)) => RecordWrite::Update {
            collection,
            rkey,
            record,
        },
        _ => RecordWrite::Delete { collection, rkey },
    };
    let store = open(store, false)?;
    let done = store.write(did, &[one], now).map_err(|e| e.to_string())?;
    let shown = match done.records.first().copied().flatten() {
        Some(cid) => format!(" {cid}"),
        None => String::new(),
    };
    match done.seq {
        Some(seq) => println!(
            "{action} at://{did}/{collection}/{rkey}{shown}: revision {}, event {seq}",
            done.rev
        ),
        None => println!(
            "{action} at://{did}/{collection}/{rkey}{shown}: the record is already that, \
             so nothing was committed"
        ),
    }
    Ok(())
}

/// Asks a relay to read this server's firehose. `relay` is a host name, or
/// a URL for one reached otherwise, as in tests. It gives up after a minute, so
/// that a relay which sends a byte now and then keeps nobody waiting: not the other
/// relays, which are asked after it, and not whoever runs a command.
fn request_crawl(relay: &str, hostname: &str) -> Result<(), Failed> {
    let failed = |why, answered| Failed { why, answered };
    let relay_base = relay.trim_end_matches('/');
    let base = if relay_base.contains("://") {
        relay_base.to_owned()
    } else {
        format!("https://{relay_base}")
    };
    // A plain domain name needs no escaping in JSON.
    check_hostname(hostname).map_err(|why| failed(why, false))?;
    let body = format!("{{\"hostname\":\"{hostname}\"}}");
    let answer = solarpds_fetch::request(
        "POST",
        &format!("{base}/xrpc/com.atproto.sync.requestCrawl"),
        &[("content-type", "application/json")],
        body.as_bytes(),
        &solarpds_fetch::Limits {
            deadline: Some(Instant::now() + Duration::from_secs(60)),
            ..Default::default()
        },
    )
    .map_err(|e| failed(format!("{relay}: {e}"), false))?;
    // Any success will do: `serve --crawl` asks until there is one, and what a
    // relay answers is nothing but that.
    if !(200..300).contains(&answer.status) {
        let said = solarpds_fetch::printable(&answer.body, 300);
        return Err(failed(format!("{relay}: {} {said}", answer.status), true));
    }
    Ok(())
}

/// The `app-password` command.
fn app_password(args: &[String]) -> Result<(), String> {
    let privileged = args.iter().any(|a| a == "--privileged");
    let plain: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--privileged")
        .collect();
    let (store, did, rest) = match plain.as_slice() {
        [store, did, rest @ ..] => (*store, *did, rest),
        _ => return Err(USAGE.into()),
    };
    let store = match rest {
        ["revoke", _] => open_to_end(store)?,
        _ => ToEnd(open(store, false)?),
    };
    let account = account_of(&store, did)?;
    match rest {
        ["create", name] => {
            let password = store
                .create_app_password(&account, name, privileged, now_micros()?)
                .map_err(|e| e.to_string())?;
            let kind = if privileged { "privileged " } else { "" };
            println!("{kind}app password {name:?} for {did}: {password}");
            println!("it is shown this once; revoking it signs out what it signed in");
        }
        ["list"] if !privileged => {
            for listed in store.app_passwords(&account).map_err(|e| e.to_string())? {
                let kind = if listed.privileged {
                    ", privileged"
                } else {
                    ""
                };
                let when = solarpds_repo::datetime(listed.created);
                println!("{}  made {when}{kind}", listed.name);
            }
        }
        ["revoke", name] if !privileged => {
            if !store
                .revoke_app_password(&account, name)
                .map_err(|e| e.to_string())?
            {
                return Err(format!("{did} has no app password named {name:?}"));
            }
            println!("revoked {name:?}; its sessions are signed out");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// The account with this DID, or what to say if the store has none.
fn account_of(store: &Store, did: &str) -> Result<Account, String> {
    let account = store.account(did).map_err(|e| e.to_string())?;
    account.ok_or_else(|| no_account(did))
}

/// What to say to whoever names an account that a store does not have: many type the handle,
/// which two of the commands take.
fn no_account(did: &str) -> String {
    let hint = match did.starts_with("did:") {
        true => "",
        false => ". This wants the DID, did:…, which `solarpds accounts <store>` shows",
    };
    format!("no account {did} in that store{hint}")
}

/// The `password` command.
fn password(args: &[String]) -> Result<(), String> {
    let keep_sessions = args.iter().any(|a| a == "--keep-sessions");
    let plain: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--keep-sessions")
        .collect();
    match plain.as_slice() {
        [store, did] => {
            let store = open_to_end(store)?;
            let account = account_of(&store, did)?;
            // What does not read is codes as well, and goes like them.
            let had_codes = !matches!(store.codes(&account), Ok(None));
            let password = store
                .set_account_password(&account, keep_sessions, now_micros()?)
                .map_err(|e| e.to_string())?;
            println!("account password for {did}: {password}");
            println!(
                "it is shown this once, and approves apps on this server's own page; \
                 an app that asks for a password itself is given an app password"
            );
            if keep_sessions {
                println!("apps approved before stay signed in");
            } else {
                println!("apps approved before are signed out");
            }
            if had_codes {
                println!(
                    "sign-in codes are switched off; the page /account/settings switches them on \
                     again"
                );
            }
            // They are made with it as well, on this server's own page.
            if !store
                .app_passwords(&account)
                .map_err(|e| e.to_string())?
                .is_empty()
            {
                println!(
                    "app passwords go on: revoke those you do not know, if somebody else had the \
                     old password"
                );
            }
        }
        [store, did, "remove"] if !keep_sessions => {
            let store = open_to_end(store)?;
            let account = account_of(&store, did)?;
            if !store
                .remove_account_password(&account)
                .map_err(|e| e.to_string())?
            {
                return Err(format!("{did} has no account password"));
            }
            println!("removed; no app can be approved, and those approved before are signed out");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// The `sessions` command.
fn sessions(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let [store, did, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    match rest {
        ["list"] => {
            let store = open(store, false)?;
            let account = account_of(&store, did)?;
            let now = store.oauth_now(now_micros()?).map_err(|e| e.to_string())?;
            store
                .list_oauth_sessions(&account, now, |session| {
                    // The app chose what it is called and what it asked for,
                    // and neither may drive the terminal. They are shown
                    // whole: the store holds them to a size, and a cut would
                    // hide what else was asked.
                    let shown = |text: &str| solarpds_fetch::printable(text.as_bytes(), text.len());
                    println!("{}  {}", base64url(&session.id), shown(&session.client_id));
                    println!(
                        "  signed in {}, last refreshed {}",
                        solarpds_repo::datetime(session.created),
                        solarpds_repo::datetime(session.refreshed)
                    );
                    println!("  asked for {}", shown(&session.asked));
                    if session.scope != session.asked {
                        println!("  was given {}", shown(&session.scope));
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        ["revoke", id] => {
            let named = from_base64url(id)
                .and_then(|bytes| SessionId::try_from(bytes).ok())
                .ok_or_else(|| format!("{id:?} is not a session's id: `list` gives them"))?;
            let store = open_to_end(store)?;
            let account = account_of(&store, did)?;
            if !store
                .end_oauth_session(&account, &named)
                .map_err(|e| e.to_string())?
            {
                return Err(format!("{did} has no session {id}"));
            }
            println!("signed out {id}");
        }
        ["revoke-all"] => {
            let store = open_to_end(store)?;
            let account = account_of(&store, did)?;
            store
                .end_oauth_sessions(&account)
                .map_err(|e| e.to_string())?;
            println!("every app approved for {did} is signed out");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// The `request-crawl` command.
fn request_crawl_command(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut hostname = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--hostname" => hostname = Some(rest.next().ok_or("--hostname needs a value")?),
            _ => plain.push(arg.as_str()),
        }
    }
    let ([relay], Some(hostname)) = (plain.as_slice(), hostname) else {
        return Err(USAGE.into());
    };
    check_hostname(hostname)?;
    request_crawl(relay, hostname).map_err(|failed| failed.why)?;
    println!("{relay} was asked to read {hostname}");
    Ok(())
}

/// A host name as the server is reached by: a plain domain name.
fn check_hostname(hostname: &str) -> Result<(), String> {
    if Handle::new(hostname).is_err() {
        return Err(format!("{hostname:?} is not a plain domain name"));
    }
    Ok(())
}

/// What to say when the server starts of accounts whose spaces are not on, if
/// there are any that are active: one line, however many there are. It says what
/// can be done and not what is missing, since everything else works without, and
/// nobody must take it for an error. Nor does it keep the server from starting
/// if it cannot be found out.
fn spaces_off(store: &Store, path: &str) -> Option<String> {
    let found = store.spaces_off().ok()?;
    let one = found.one?;
    Some(if found.off == 1 {
        format!(
            "spaces, which some newer apps use, can be switched on with \
             `solarpds spaces on {path} {one}`"
        )
    } else {
        format!(
            "spaces, which some newer apps use, can be switched on for {} of {} accounts with \
             `solarpds spaces on`: `solarpds spaces list {path}` says for which",
            found.off, found.active
        )
    })
}

/// Serves the store over HTTP until the process is stopped.
fn serve(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut hostname, mut listen) = (None, "127.0.0.1:2583");
    let mut crawl = Vec::new();
    let mut services = Vec::new();
    let (mut plc, mut copy_to) = (None, None);
    let mut waking = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--waking" => waking = true,
            "--hostname" => hostname = Some(rest.next().ok_or("--hostname needs a value")?),
            "--listen" => listen = rest.next().ok_or("--listen needs a value")?,
            "--crawl" => crawl.push(rest.next().ok_or("--crawl needs a relay")?.clone()),
            "--service" => {
                let given = rest.next().ok_or("--service needs <did#service>=<url>")?;
                let (target, url) = given
                    .split_once('=')
                    .ok_or("--service needs <did#service>=<url>")?;
                services.push((target, url));
            }
            "--plc" => plc = Some(rest.next().ok_or("--plc needs a URL")?),
            "--copy-to" => copy_to = Some(rest.next().ok_or("--copy-to needs a folder")?),
            _ => plain.push(arg.as_str()),
        }
    }
    let ([path], Some(hostname)) = (plain.as_slice(), hostname) else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?.writable().map_err(|e| e.to_string())?;
    // Room for whoever has to end something when the disk is full. A server without it
    // is one all the same.
    match store.keep_spare() {
        Ok(true) => {}
        Ok(false) => note(format_args!(
            "{path}.spare is not a file of this program's, and is left as it is: on a full disk \
             nothing will be kept free for signing an app out"
        )),
        Err(e) => note(format_args!(
            "{path}.spare has not all the room that is to be kept free for signing an app out \
             when the disk is full: {e}"
        )),
    }
    renew::say_ahead(&store, path);
    // On a box with a supervisor, writes stay closed until the wake
    // checklist passes, however the server last stopped: a battery that
    // ran out leaves the store saying awake. A server started again since
    // the checklist passed, in the same boot of the machine, as after a
    // crash or an upgrade, leaves writes as they are. That is looked at first,
    // since the write lock may be somebody else's for a while, and again under
    // the lock, since `wake` may open writes between the two.
    let closed = |p: &solarpds_store::Power| !(p.state.writes_open() && p.set_this_boot);
    if waking && closed(&store.power().map_err(|e| e.to_string())?) {
        store
            .set_power_when(
                closed,
                solarpds_store::PowerState::Waking,
                None,
                now_micros()?,
            )
            .map_err(|e| e.to_string())?;
    }
    let off = spaces_off(&store, path);
    let mut app = App::new(
        store,
        Config {
            hostname: hostname.clone(),
        },
    )?;
    for (target, url) in services {
        app.set_service(target, url)?;
    }
    if let Some(plc) = plc {
        app.set_plc(plc)?;
    }
    if let Some(folder) = copy_to {
        app.set_copies(copying::whole(folder)?)?;
    }
    if !crawl.is_empty() {
        let named = hostname.clone();
        let request = move |relay: &str| request_crawl(relay, &named);
        app.set_crawl(Crawl::new(hostname, crawl, Box::new(request)));
    }
    let listener = TcpListener::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    println!("listening on {address}");
    // Standard output may be a pipe that someone is waiting on.
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    if let Some(off) = off {
        // Whoever waited for the first line may have gone since.
        let _ = writeln!(std::io::stdout(), "{off}");
    }
    Err(solarpds_server::serve(listener, app, Limits::default()).to_string())
}

/// Says something on standard error. `eprintln!` panics if the write fails, as
/// when whatever read the errors has gone, and a panic ends the whole process:
/// a line is not worth that. It goes in one piece, since whoever reads only what
/// comes first should have the reason too.
fn note(what: std::fmt::Arguments<'_>) {
    let _ = std::io::stderr().write_all(format!("solarpds: {what}\n").as_bytes());
}

/// One number from a `/proc/self` file whose lines look like `name: value`.
/// Linux only; elsewhere there is no such file and this returns `None`.
fn proc_value(file: &str, name: &str) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/self/{file}")).ok()?;
    let line = text.lines().find(|l| l.starts_with(name))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn main() -> ExitCode {
    let code = run();
    // For measuring: set SOLARPDS_PEAK_MEMORY to have the peak printed.
    if std::env::var_os("SOLARPDS_PEAK_MEMORY").is_some() {
        // The most memory resident at once, and the bytes sent to storage,
        // both as the kernel counted them for this process.
        if let Some(kib) = proc_value("status", "VmHWM:") {
            eprintln!("peak resident memory: {kib} KiB");
        }
        if let Some(bytes) = proc_value("io", "write_bytes:") {
            eprintln!("bytes written to storage: {bytes}");
        }
    }
    code
}

fn run() -> ExitCode {
    // Arguments that are not valid text are refused, not a crash.
    let args: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(|a| a.into_string())
        .collect();
    if let Some(usage) = args.as_deref().ok().and_then(usage::asked) {
        // Whoever reads it may have seen enough before its end.
        let _ = writeln!(std::io::stdout(), "{usage}");
        return ExitCode::SUCCESS;
    }
    // Whoever got one command wrong is not helped by the lines of all the others.
    let fails = |why: String| match why == USAGE {
        true => failed(&usage::misused(args.as_deref().unwrap_or_default())),
        false => failed(&why),
    };
    // Each is called by its address. Called by name they were all made part of this one
    // function, and every command then held as much of the stack as the hungriest needs.
    let result = match args.as_deref().map(<[String]>::split_first) {
        Err(_) => Err("arguments must be valid UTF-8".into()),
        Ok(Some((command, rest))) => {
            let command: fn(&[String]) -> Result<(), String> = match command.as_str() {
                "import" => import,
                "export" => export,
                "accounts" => accounts::accounts,
                "record" => record,
                "identity" => identity,
                "blobs" => blobs,
                "copy" => copying::copy,
                "create-account" => create_account,
                "signing-key" => signing_key,
                "write" => write,
                "serve" => serve,
                "request-crawl" => request_crawl_command,
                "number-past" => number_past::number_past,
                "renew" => renew::renew,
                "app-password" => app_password,
                "password" => password,
                "sessions" => sessions,
                "birth-date" => birth_date::birth_date,
                "plc" => plc::plc,
                "recover" => recovering::recover,
                "spaces" => return spaces::spaces(rest).unwrap_or_else(fails),
                "move-in" => moving::move_in,
                "move-out" => moving::move_out,
                "bring-posts" => moving::bring_posts,
                "let-in" => letting::let_in,
                "let-out" => letting::let_out,
                "activate" => activating::activate,
                "announce" => activating::announce,
                "deactivate" => deactivate,
                "delete-account" => deleting::delete_account,
                "power" => power::power,
                "owner" => owner::owner,
                "front-page" => front_page::front_page,
                "wind-down" => power::wind_down,
                "wake" => power::wake,
                _ => |_| Err(USAGE.into()),
            };
            command(rest)
        }
        Ok(None) => Err(USAGE.into()),
    };
    result.map_or_else(fails, |()| ExitCode::SUCCESS)
}

/// Says why a command came to nothing.
fn failed(why: &str) -> ExitCode {
    note(format_args!("{why}"));
    ExitCode::FAILURE
}

#[cfg(test)]
mod request_crawl_tests;
/// A folder for a store, as the tests of the store have it.
#[cfg(test)]
#[path = "../../store/tests/common/mod.rs"]
mod store_common;

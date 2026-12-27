# Review of 2af7278 and what came of it: signing in with OAuth (build plan step 7)

Reviewed at d5a7069 and 2af7278, and what was changed for it at 58add5f, at
4f3ff35, at 1383651, at cb3dde4 and at 832ada6, against docs/oauth.md,
docs/store.md, docs/server.md, docs/trying-it.md, atproto's OAuth
specification, the RFCs it names and the reference's packages from npm. The
code: crates/oauth, crates/fetch, crates/server/src/oauth and the parts of
crates/server/src/respond that take a token, crates/store/src/oauth.rs, and
`password` and `sessions` in crates/cli. Every reviewer was an AI agent, as the
author was. No person has read this code yet.

Each reviewer had one way of looking and a worktree of their own: a stranger
with no account, an app that lies, whoever has stolen a token, the checks on
every request, the store across crashes and upgrades, clients nobody here
wrote, what it costs, and whether the docs and the tests are true. The first
run was at d5a7069 and a usage limit ended six of its eight reviewers early.
What they had found by then was taken in, and the rest was started again at
2af7278.

Then four readers who had not seen any of it read what had been changed,
2af7278 to 58add5f, for fixes that were wrong, were half of one or broke
something else. They found eighteen things more, two of them brought in by the
fixes and worse than what those had mended (30, 34).

Three more read what had been changed for those, 58add5f to 4f3ff35. They found
eight things, and two of the four that are faults of the program had again come
in with a mend (48, 50).

Two read the changes for those, 4f3ff35 to 1383651. The machine they worked on
was started again before either had reported. What is said of theirs here is
from the tests, the patches and the logs they left, and nobody was given it to
refute. The author had found one of the two faults of the program by then as
well (56).

Two more read the changes for those, 1383651 to cb3dde4, and one of the two
this record as well. The machine was started again under them too, but what
they had written down was kept, and each had another who tried to refute it.
Four of the six things they found are of what is written or tested. The
reader's own mend for the first (61) was tried on a real client by whoever was
to refute it, and signed people out. It was not taken.

One more read what the author did in its place, cb3dde4 to b963b42. They proved
on paper what the new rule has to hold, found the step of it that did not
follow (67), and showed it on a real client. They found five things, all low,
and another who tried to refute them could not.

In the first reading the author ran each finding's test at the commit it was of
before mending anything. In the second and the third, what one reader found was
given to another to refute, and in the fifth and the sixth. All of it held, two
things as less grave than they were reported (31, 49).

## Summary

Nobody found a way into an account without its password or an app's key, or a
way for an app to write more than it had been given. The nearest was a write
already under way when its app password was taken back (10). Tokens, codes and
proofs were good for what they say, except that a token that had run out could
be taken where the clock was or had been wrong (14, 15, 32, 49, 56, 61), and
that a proof used once could move a session on twice more (24). No kill, full
disk or race lost a session or a record.

What was found is about the edges. A stranger could keep the owner from signing
in to an app for the first time (1, 2), learn which apps are in use (3), have
the server connect to the owner's own IPv6 network (4) and fill the log (17).
The sign-in page could be opened below the name of who asks (5) and left things
out (6 to 9). An app password that had been revoked could finish what it had
begun (10). One client library could not sign in once its app asked for much
(22). A thief with an app's token and its key could go unnoticed for days (25).

The second reading was of the changes. One app dated ahead by a wrong clock
could sign every other app out (30), and an app with a slow upload in every
place left everyone else one place between them (34). Both are what a mend for
something smaller had done.

The third was of the changes to those. An app with a key could be told for days
on end that its keys could not be read, when nobody had tried (48). Like most
of what was found of sessions it takes a clock that was once wrong, and on a
board without a clock of its own that is to be expected.

The fourth found that two mends of the third were short by one case each (56,
57), and that a test the author had changed could no longer fail (58). The
fifth found that the first of those mends was still short by one (61), and two
limits that docs/oauth.md had not told, or not in full (62, 63). The rule for
old tokens had been mended three times before (32, 49, 56). It no longer asks
whether a date is ahead of the clock, but whether the server remembers giving
that token.

The sixth found that it did not remember what it gave a second time (67), which
is the fifth time that a mend brought in something of its own (30, 34, 48, 50,
67). Whoever changes how sessions end should have it read by someone else.

What was found is mended, but for two things that are left on purpose (31, 69)
and three that docs/oauth.md tells now (62, 63, 68). Each has a test but 19,
23, 42, 54, 55, 64 and 65, which are of what is written, and 36 and 51, which
the build checks. test-runs.txt has the tests before and after: of the first
reading at 2af7278, of the second at 58add5f, of the third at 4f3ff35, of the
fourth at 1383651, of the fifth at cb3dde4 and of the sixth at b963b42. Each
finding fails there and each control passes, but for these:

- 4, 29 and 60 were not run there, and nor were the tests that stand beside the
  code, one each of 21, 47 and 53.
- 21, 43 to 47, 52, 53, 58 and 59 are rules that held and that no test held, so
  their tests pass there as well.
- 62, 63, 68 and 69 failed as their readers wrote them. The tests hold what is
  written of them now, so they were turned round.
- The tests of 70 hold what was so all along, and it is docs/oauth.md that was
  put right.

| # | severity | finding | sure | test |
| --- | --- | --- | --- | --- |
| 1 | medium | three networks can keep the owner from signing in to an app that is new here | sure | server-review21_stranger_turns.rs |
| 2 | medium | one address with eight documents that have keys can do the same for apps with a key | sure | server-review21_stranger_assertions.rs |
| 3 | low | a stranger can tell which apps someone here is signed in to | sure | server-review21_stranger_known_apps.rs |
| 4 | low | a name that points at an address of the owner's own IPv6 network is connected to | sure of the code; not tried, for want of IPv6 | `next_door` and `own_address` in crates/fetch |
| 5 | medium | an app can have the page opened at the password field, below who asks | sure, seen in Chromium | server-review21_app_opened_lower_down.rs |
| 6 | low | `transition:generic` gets a token for every method of the messages service, which the page does not say | sure; what a real service does with one is not known | server-review21_app_any_method.rs |
| 7 | low | a permission set's title can seem to close its quotation | sure | server-review21_app_title_marks.rs |
| 8 | low | an app that may only know whose account it is can read all of one that is switched off | sure | server-review21_app_switched_off.rs |
| 9 | low | an app can keep its use of the private preferences out of what the page says first | sure | server-review21_app_preferences.rs |
| 10 | medium | a write under way goes on after its app password is revoked | sure | server-review21_requests_revoked_app_password.rs |
| 11 | medium | an app's upload loses its place to connections that ask for nothing | sure | server-review21_requests_upload_gives_way_first.rs |
| 12 | low | an app used every fifty days is signed out after one lost answer | sure | server-review21_thief_idle.rs |
| 13 | medium | an app whose new key has the old one's name is refused for ever, and not told to sign in again | sure | server-review21_thief_same_kid.rs |
| 14 | medium | one commit made while the clock was a year ahead stops sessions ending on a box started daily | sure | oauth-review21_thief_clock_once_ahead.rs, and that the server asks those rules, server-review23_truth_hour_in_the_server.rs |
| 15 | low | a token that ran out is taken by a server that starts with its clock behind | sure | server-review21_store_old_token_clock_behind.rs |
| 16 | low | Allow and Sign out say "went wrong here" while another program has the store | sure | server-review21_store_pages_while_store_busy.rs |
| 17 | medium | strangers from many networks can fill the log | sure of the fault; the rate is from a stand-in for DNS | server-review21_store_log_filled_by_strangers.rs |
| 18 | low | `solarpds sessions list` does not say what an app was given | sure | cli-review21_store_sessions_list_what_was_given.rs |
| 19 | low | a command in docs/trying-it.md fails where the guide leaves its reader | sure | none, it is a document |
| 20 | low | an app on a host without TLS 1.3 is not told that this is why | sure | server-review21_truth_tls_text.rs |
| 21 | low | eleven rules hold that no test would miss | sure | server-review21_truth_unheld_rules.rs, and one in crates/server/src/oauth/pages/apps.rs |
| 22 | medium | `@atcute/oauth-node-client` cannot sign in once an app with a key asks for about 410 characters of scope | sure, seen with the library | server-review21_clients_par_answer.rs |
| 23 | low | docs/oauth.md leaves out several differences and has some figures wrong | sure | none, it is a document |
| 24 | low | whoever reads one refresh in a log can sign the app out with it | sure | server-review21_thief_used_proof.rs |
| 25 | low | a thief with an app's token and its key who waits for the app each time goes unnoticed for days | sure, in a model | oauth-review21_thief_in_step.rs |
| 26 | low | an `atproto-proxy` header with nothing in it is refused, and the official client can only leave the header out by sending it empty | sure | server-review21_requests_empty_proxy_header.rs |
| 27 | low | SQLite works out the session's statement again at every request of an app, and three times for a write | sure, counted | store-review21_cost_session_statement.rs |
| 28 | low | base64url is read by looking for each character along a list | sure, counted | repo-review21_cost_base64url.rs |
| 29 | low | a long proof costs several times as much once two come at once | sure, in the static build | `what_is_long_is_read_one_at_a_time…` in crates/server/src/oauth/desk_tests.rs |
| 30 | medium | one app signed in to while the clock was ahead signs every other app out once the clock is behind | sure, seen with the reference's client | server-review22_sessions_one_app_dated_ahead.rs |
| 31 | low | an answer more than a minute late signs out an app of several programs with one place for its tokens | sure; which real apps are so is not known | oauth-review22_sessions_late_answer.rs, which holds it as it is |
| 32 | low | after a clock up to thirty days ahead, new access tokens are good until it catches up | sure | oauth-review22_sessions_hour_stands_still.rs |
| 33 | low | a first access token is over before it is used if the clock is put right between Allow and the exchange | sure | server-review22_sessions_clock_put_right.rs |
| 34 | medium | an app with an upload in every place leaves everyone else one place between them | sure | server-review22_strangers_uploads_hold_places.rs |
| 35 | low | one network can have 140 seconds of turns in five minutes, not a hundred | sure | `who_waited_for_the_end…` in crates/server/src/oauth/outside_tests.rs |
| 36 | low | the turn kept for apps with a session has no lookup left for it | sure | an assertion in crates/server/src/oauth/outside.rs that the build checks |
| 37 | low | where two people have accounts, whoever signs in to one that is switched off is not told what the app can read | sure | server-review22_grants_switched_off.rs |
| 38 | low | what the page says of a switched-off account is not so | sure | the same |
| 39 | low | an app that adds to its list turns away whoever is at the page | sure | server-review22_grants_list_changed.rs |
| 40 | low | a permission set's title can still seem to end its quotation | sure, seen in Chromium | server-review21_app_title_marks.rs |
| 41 | low | an app that says it runs on this device is not named beside the buttons | sure | server-review22_grants_beside_the_buttons.rs |
| 42 | low | docs/oauth.md and two sentences of this record were not so | sure | none, they are documents |
| 43 | low | no test holds that a record, or what is passed on, gives up its place last | sure | server-review22_truth_other_bodies_give_way_last.rs |
| 44 | low | no test holds that the page names the app beside the buttons | sure | server-review22_grants_beside_the_buttons.rs |
| 45 | low | no test holds that a repeat which is written down says which token was last brought | sure | oauth-review22_truth_repeat_written_down.rs |
| 46 | low | no test holds that an assertion signed by nobody known does not end the session | sure | server-review22_truth_signed_by_nobody.rs |
| 47 | low | no test holds that long proofs are read one at a time | sure | `what_is_long_is_read_one_at_a_time…` in crates/server/src/oauth/desk_tests.rs |
| 48 | medium | an app with a key is told that its keys cannot be read when nobody has tried, on a box that is off at night, once a post was dated ahead | sure, seen with the reference's client | server-review23_sessions_keys_look_not_due.rs |
| 49 | low | an access token that ran out is good again once the app refreshes, in a session dated ahead | sure | oauth-review23_sessions_token_before_the_last.rs |
| 50 | low | a code used days ago ends its session where the clock is behind the newest post | sure | server-review23_sessions_used_code_young_again.rs |
| 51 | low | with glibc the turn kept for apps with a session can still have no lookup | sure | an assertion in crates/server/src/oauth/outside.rs that the build checks |
| 52 | low | no test holds that the server asks the rules what time it is for a session | sure | server-review23_truth_hour_in_the_server.rs |
| 53 | low | no test holds four smaller rules of the second changes | sure | server-review23_truth_a_quarter_of_the_places.rs, server-review23_truth_off_is_said_of_each_account.rs, server-review23_page_off_field.rs and one in crates/server/src/oauth/outside_tests.rs |
| 54 | low | four comments and the size of the program are of an earlier state | sure | none, they are words |
| 55 | low | two sentences of this record are not so | sure | none, it is a document |
| 56 | low | an access token that ran out is good again if the answer to the next refresh is lost, in a session dated ahead | sure, seen with the whole server | oauth-review24_sessions_token_after_a_lost_answer.rs |
| 57 | low | a code used days ago ends its session where the clock is past the newest post and before the sign-in | sure | server-review24_sessions_used_code_before_the_sign_in.rs |
| 58 | low | the test that a session ended while a body is parsed writes nothing cannot fail for a record | sure | the same, in crates/server/tests/oauth_requests.rs, and server-review24_rest_second_look_at_a_record.rs |
| 59 | low | no test holds three smaller rules of the third changes | sure | server-review24_rest_used_code_grows_old.rs, server-review24_rest_key_gone_while_dated_ahead.rs and oauth-review24_rest_forgotten_before_the_last.rs |
| 60 | low | three tests fail when they are run as 32-bit ARM under emulation | sure | the same three, two in server-review21_store_log_filled_by_strangers.rs and one in crates/server/tests/oauth_desk.rs |
| 61 | low | an access token that ran out is good again when the clock comes to the date it was given while the clock was ahead | sure, seen with the whole server | oauth-review25_code_token_good_again_at_its_date.rs |
| 62 | low | docs/oauth.md says too little of when an old code is taken for new | sure, seen with the whole server | oauth-review25_code_used_code_where_time_stands_still.rs |
| 63 | low | a thief who comes first with a code keeps the session if the clock is put right before the app comes, and no document says so | sure, seen with the whole server | oauth-review25_code_thief_first_and_the_clock_put_right.rs |
| 64 | low | eleven things in this record are not so | sure | none, it is a document |
| 65 | low | docs/oauth.md is wrong about where the account password is typed, and about four smaller things | sure | none, it is a document |
| 66 | low | two tests fail in an optimised build though the server does right | sure | the same two, in crates/server/tests/oauth_requests.rs and server-review24_rest_second_look_at_a_record.rs |
| 67 | low | an access token given a second ago is refused, and the app signed out, where answers were lost for a quarter of an hour before | sure, seen with the reference's client | oauth-review26_code_given_again_for_a_while.rs |
| 68 | low | after a store is put back from a copy, every access token given since the copy is good again in a session dated ahead | sure, seen with the whole server | oauth-review26_code_store_put_back.rs |
| 69 | low | a comment says that a session forgotten among a thousand cannot be signed out for that | sure | oauth-review26_code_forgotten_by_a_full_table.rs |
| 70 | low | two sentences of docs/oauth.md promise more, or warn of more, than is so | sure | oauth-review26_code_used_code_and_a_later_post.rs, server-review23_truth_hour_in_the_server.rs |

The tests are in `crates/*/tests/`, without the crate's name in front.
`probes/` has what played the random lives and the clocks that step, and
`probes/run.sh` runs it.

## Findings

The commit that mends each is named at its end.

### A stranger with no account

**1. Three networks can keep the owner from signing in to an app that is new
here.** To let an app in, the server has to read the app's document, which
takes one of three turns. A server that answers slowly holds a turn for twenty
seconds. Three networks asking about three such servers held them all, and a
push for an app nobody here had used waited five seconds and got 503. Apps in
use went on. There are now eight turns, and what one network's requests may
hold in five minutes is limited, so it takes about twenty networks. More than
that still can. (`cb5ee43`)

**2. One address can do the same for apps with a key.** What an app signs to
say who it is may be used once, so each is remembered, 512 in all. Eight apps
of a stranger's with 64 each filled the list, from one address and with no turn
taken, and every other app with a key got 503. Whoever has the most in the list
now makes room. (`cb5ee43`)

**3. A stranger can tell which apps someone here is signed in to.** An app in
use was let past the count of what one network may ask. A stranger who had
spent that count and then named an app was told 201 for one in use and 429 for
one that is not. Nobody is let past now. What is left is that a document read
in the last ten minutes is answered from memory, which says that somebody asked
about the app, not who. (`cb5ee43`)

**4. A name can point at a device in the owner's home, over IPv6.** The
reviewer reported this as not tried. Devices in a home have public IPv6
addresses, so the check that keeps requests off private addresses let them by.
Nothing would be said to one before its certificate was checked, but that it
answers can be told. An address with this machine's own first 56 bits is now
left out. The machine this was written on has no IPv6, so that has been tried
with made-up addresses only. (`64bf3b4`)

### An app that lies

**5. An app can have the page opened at the password field.** The app writes
the address the browser opens. With `#password` on its end, Chromium opened the
page 904 pixels down, past who asks and what for, and in a small pop-up window
only the field and the buttons showed. The page now sends
`Document-Policy: force-load-at-top`, which Chromium keeps to, and names the
app again beside the buttons for browsers that do not know the header. Firefox
and Safari have not been tried. (`6e95fa7`)

**6. `transition:generic` gets a token for every method of the messages
service.** Asked for a token that names no method, the server gave one for
`did:web:api.bsky.chat`, as the reference does. The page says nothing of
messages for that scope. Such a token now needs `transition:chat.bsky`, which
differs from the reference on purpose. What the real service does with one is
not known. (`6e95fa7`)

**7. A set's title can seem to close its quotation.** The page has the title in
quotation marks and took those marks out of it, but not two apostrophes side by
side, nor six others that look like the end of a quotation. All of them were
made one apostrophe, and that was not enough: see 40. Nothing could get out of
the text into the page's HTML. (`6e95fa7`)

**8. An app that may only know whose account it is can read all of one that is
switched off.** Others are refused such a repository and any app signed in to
the account is not, as in the reference. The page said only that it could not
be written to, and now says that it can be read. See 37 and 38. (`6e95fa7`)

**9. An app can keep the private preferences out of what the page says first.**
It names eight methods at each service and then says how many more there are,
so eight made-up ones that come earlier in the alphabet hid the two that read
and change the preferences kept here. They have a line of their own now.
(`6e95fa7`)

### The checks on every request

**10. A write under way goes on after its app password is revoked.** The token
was looked at when the request's head came. If the password was revoked while
the body was still on its way, the record was written, the preferences changed,
the file kept, or the token for another service signed. A session of an OAuth
app was looked for again once the body was there, and now an app password is
too. This is older than OAuth. (`0671638`)

**11. An app's upload loses its place first.** When every place is taken, a
connection makes room for a new one. An upload with an OAuth token was counted
among those that had asked for nothing, so as many quiet connections as there
are places ended it. It is now among the last to go, as one with an app
password was. That went too far: see 34. (`0671638`)

### Whoever has stolen a token, or lost an answer

**12. An app is signed out after one lost answer.** An app with a key has
ninety days from its last refresh. A refresh that repeats one whose answer was
lost got its tokens and was not counted as the app having come. (`cb5ee43`)

**13. A new key by the old one's name is refused for ever.** An app that lost
its key and gave the new one the same name was told `invalid_client`, which the
reference's client takes for something that passes. It is told `invalid_grant`
now and has people sign in again, as docs/oauth.md said it would. (`cb5ee43`)

**14. One commit from the future stops sessions ending.** Ages are judged by
the newest time in the store if that is later than the clock. After a commit
made a year ahead by mistake, every start began at that moment again, so on a
box started each morning nothing grew older than a day. The first mend counted
the sessions' own last refreshes too, for everyone, and that was worse: see 30.
Each session's own last refresh now counts for that session alone. (`cb5ee43`,
`66776ac`)

### The store

**15. A token that ran out is taken by a server whose clock is behind.** The
newest time in the store was that of the newest commit, and someone who reads
and seldom posts has none for weeks. The time of the session's own last refresh
counts now. (`1380943`)

**16. The page says something went wrong while another program has the store.**
An app was told to come again, and a person who pressed Allow was told to look
in a log that had nothing. The page now says that another program is using the
data and to try again. (`1380943`)

**17. Strangers can fill the log.** Each app that could not be reached left a
line with its whole address, up to 2 KB. One network came to about 18 MB a day.
From new networks each time, with a stand-in for DNS that answered in 20 ms, it
was 26 GB a day. Nine such lines are written in five minutes now, each cut
short, and then one that says there were more. (`1380943`)

**18. `solarpds sessions list` does not say what an app was given.** For an app
that asks by the name of a permission set, that is what the set held on the
day, and the page cuts it short because "the command line has all of it". It
has it now. (`1380943`)

**19. A command in the guide fails.** `$did` is set in a terminal that `serve`
then keeps. The guide sets it again, and says where the built program is.
(`1380943`)

### What the docs and the tests say

**20. An app without TLS 1.3 is not told so.** It got "could not be reached",
of an address everything else reaches. The answer now says how this server
asks, the same words whatever the address. (`890c2b8`)

**21. Eleven rules that no test held.** The reviewer changed the source in one
place at a time, 148 times, and ran everything. 121 changes made a test fail.
Of the other 27, sixteen were judged to change nothing anyone could see, and
eleven took away a rule and were not noticed. The rules themselves held. Ten
are in `server-review21_truth_unheld_rules.rs`, each with what was changed.
Each of the ten changes was made once more, and its test failed. The eleventh
rule, that the password is asked for again after ten minutes, is tested beside
the page. (`890c2b8`, `a6497a4`)

### Clients nobody here wrote

**22. `@atcute/oauth-node-client` cannot sign in once an app asks for much.**
The answer to a push had the whole request in it with every scope written out.
That library (3.2.0) reads none over 1,024 bytes. Fourteen kinds of record came
to 1,004 and fifteen to 1,048, and then the library gave up on an answer that
said 201. What is asked for is now sealed by its places in the list the app's
document has, so the answer is about 520 bytes with a key, and stays under 800
with a hundred scopes. The library itself has since signed in with eighteen,
and with six `rpc:` scopes. The page's address is shorter for it as well: its
limit is 8,000 bytes where it was 12,000, and nginx and Caddy take that as they
come. (`0a30ec6`)

**23. The docs leave things out.** The lists of what differs from the reference
and of what is looser than the specification were short, and a few figures were
old or wrong. (`0a30ec6`, `890c2b8`)

### Whoever has stolen a token, looked at again

**24. Whoever reads one refresh in a log can sign the app out.** A proof that
was used before is answered as it was the first time, for a browser that lost
the answer. The same proof was also taken with the refresh token in that
answer, and with the one after, each time moving the session on. The app was
two behind by then, and was taken for a thief when it next came. A used proof
moves nothing now. It gave no more than a refresh token by itself does, since
whoever has one of those can revoke the session. (`e3860b5`)

**25. A thief who waits for the app is not noticed.** One with a copy of the
refresh token and the key, who refreshed halfway between two of the app's
refreshes and left what he got alone until the app had come, went on for a day
and more. This was known and in docs/oauth.md. The server took the app's own
refresh for one whose answer was lost and gave it the very tokens he had. The
row now says which token was last brought, and the app is given the generation
after his, so that he is known when he comes again: within half an hour in each
of 500 runs of the model. One who refreshes in the same minute as the app each
time still goes unnoticed for hours. (`e3860b5`)

### Every other request, looked at again

**26. An empty `atproto-proxy` header is refused.** The reference takes one
with nothing in it for none. `@atproto/api` adds the service an app is set to
use to every request that has no such header, so an app that wants one request
to go without can only send it empty. It got 400 for that, and with OAuth for
the preferences kept here as well. (`58add5f`)

### What it costs

**27. The session's statement is worked out again at every lookup.** SQLite
marks it as one whose plan may depend on the value it is given. That was
250,000 of the 271,000 instructions a lookup took, once for a request that
reads and three times for one that writes, with the store's lock held. It is
told now that a plan worked out once is kept. (`58add5f`)

**28. base64url is read by looking along a list of sixty-four.** That is older
than OAuth, but a request of an app brings two tokens to be read, about 800
characters. It is a comparison or two for each now. With 27 and this,
`getSession` went from 1.52 million instructions to 1.12 and `putPreferences`
from 2.09 to 1.19, on x86-64. The signature is 0.76 of each. (`58add5f`)

**29. A long proof costs several times as much once two come at once.** A
stranger can send one of 8 KiB made of small pieces. In the static build each
took about 0.6 ms of processor alone, 2 to 4 with two connections sending them
and 4 to 12 with sixty-two, because the threads wait for each other at the
allocator, and the server came to 12 MB. A visitor was still answered within 20
ms. Proofs and assertions over 1 KiB are parsed one at a time now, and each
takes about 0.7 ms whatever the number. An app's own is some six hundred bytes.
(`58add5f`)

### The changes, read again: sessions and time

**30. One app dated ahead signs every other out.** While the clock is behind
the newest thing in the store, as after a power cut on a board without a clock
of its own, the server goes on from the newest time it has written. The mend
for 14 counted every session's last refresh among those times. So an app that
was signed in to while the clock was two months ahead, by mistake, was taken
for the time for everybody, as soon as the clock was once behind. A step back
of five seconds after a post was enough. Every other app was then told that its
session was over, and the reference's client forgets it at that. Now what a
session's row says of the time is for that session alone. (`66776ac`)

**31. An answer more than a minute late.** An app of several programs, or of
several pages with no lock between them, keeps its tokens in one place. If an
answer is held up for more than a minute and another of them has asked again
meanwhile, the server has moved on to new tokens, and then the late answer is
written over them. The token in it was never brought by anyone, which is what a
thief's copy looks like, and the session ends. That came with the mend for 25.
It is left so, because giving the same answer for longer would hide a thief for
longer, and docs/oauth.md says it under what is not done. The same goes for two
servers over one store, of which this record once said that they sign nobody
out.

**32. Tokens that do not run out.** A session dated up to thirty days ahead
stands still until the clock has caught up, and so did its access tokens. They
now also stop 25 minutes after the session was last given any, by the time
since the server started, which nobody sets. That ends what 14 left as well:
the last token of an app that never comes again is good for 25 minutes after a
start and no longer. (`66776ac`)

**33. A first token that is over already.** The code from Allow says when it
was made. If the clock was ahead then and was put right before the app brought
it, the session was dated ahead and its first access token was judged to be
over. The time of the exchange is no earlier than that of the code now.
(`66776ac`)

### The changes, read again: strangers

**34. An app's uploads hold every place.** The mend for 11 made what an OAuth
app sends the last to go. With a slow upload in all 64 places, each newcomer
took the place of the one before, and of sixteen visitors who came at once one
to six were answered. Ending the app's session did not help. Such uploads go
last only while they have a quarter of the places or fewer. (`eed94a1`)

**35. A hundred and forty seconds of turns.** What a turn took is counted when
it ends, so a network that asked while its last one was under way was let in
once more. It is looked at again after the wait. A turn can still begin just
before the hundred seconds are full, so it comes to two minutes at the most,
and docs/oauth.md says so. (`eed94a1`)

**36. The ninth turn has nobody to look up its name.** One turn is kept for
apps that are signed in, and there were eight lookups for the whole program.
Strangers whose names never answer held all of them. There were eighteen after
it, twice the turns, because glibc goes on with a lookup after it has been
given up. That was still too few: see 51. The test runs a name server of its
own and needs root, so it is not in the repository. It failed at 58add5f and
passed after. (`eed94a1`)

### The changes, read again: the page

**37. Whoever is not known yet is not told.** The words of 8 were on the page
if it knew whose account it was: there is only one, or the app names it. With
two accounts and an app that names neither, the person was let straight
through. The page is shown once more now, after the right password, if the
account is switched off and the page had not said so. (`4f3ff35`)

**38. What it says is not so.** It said that such an app "cannot write to it".
It cannot change the records, but it could change the preferences, upload files
and act as the person elsewhere. And the next line said that Allow lets the app
do everything above. Both say what is so now. (`4f3ff35`)

**39. An app that adds to its list.** The mend for 22 kept a hash of the app's
whole list of scopes, so an app that put out a new version of itself, asking
for one thing more, turned away whoever was at the page for the old one. The
page said that its document no longer fitted what it asked for, which was not
so. The hash is of what was asked for now. (`4f3ff35`)

**40. Marks that were not on the list.** Two reviewers each found more: one
that Unicode calls a closing quotation mark, and letters that look like one
when there are two. No list has them all. The publisher's words are in an
element of their own now, with a line down its side, and there is no quotation
to end. (`4f3ff35`)

**41. "Allow lets it do everything".** An app that says it runs on this device
has no address to be named by, and beside the buttons it was only "it". Someone
who is being fooled into such a sign-in is the one who most needs to be told.
It says "something that says it runs on this device", and not to copy the
address that comes next. (`4f3ff35`)

### The changes, read again: what is written and what is tested

**42. Untrue sentences.** docs/oauth.md said that the tokens in an answer that
was lost are of no more use. The refresh token is not, but the access token in
it goes on until its own end, 25 minutes at most. In the draft of this record,
number 17 had ten lines where it is nine and a tenth that says there were more,
and the summary said that every finding had a test. (`66776ac`)

**43 to 47. Rules that no test held.** The reviewer took the mends out one at a
time, and 34 of 40 changes made a test fail. Five of the six that did not are
in the table (43, 44 and 47), and have a test each now. The sixth is the words
in an answer about a number with a fraction in it. Of 68 more changes to single
lines 48 were noticed, and 45 and 46 are from the rest. (`ea2ca91`, `4f3ff35`)

### The second changes, read again: sessions and time

**48. An app with a key is stopped for a reason that is not so.** Whether its
document is due to be read again was asked by the time all sessions go by, and
whether it has not been readable for three days by the session's own, which the
mend for 30 had parted from it. Where a post was once made with the clock two
weeks ahead or more, and the box is off at night, the first begins again at
that post each morning and the second adds up. So the document was never read,
and from the fourteenth day each refresh but the day's first was told that the
client's keys had not been readable for three days. Nobody was signed out, and
signing in again only began the fourteen days anew. Both are asked by the
session's time now. The reviewer's own patch asked both times always, and the
second reader counted that the document was then read at nearly every refresh,
110 times in twenty days. It is read 17 times. (`cc2dc87`)

**49. A token that ran out is good again.** What ends an access token in a
session dated ahead (32) was when the session was last given any. For the token
before the last that is the wrong one: it ran out, was refused, and was taken
again for 25 minutes as soon as the app refreshed, three days later in the
test. It is of use only to someone who has the app's key too. Before the mend
for 32 it had been good all the while. Tokens from before a refresh were timed
by when the session was last given one of those after that, which was not all:
see 56. The reviewer called it medium and the second reader low, for what it
takes to use it. (`cc2dc87`)

**50. A used code is new again.** A code brought twice ends its session within
ten minutes of being made. With the clock behind and nothing posted since the
sign-in, its age was judged by the time it was made and by nothing later, so
after each start whoever had found it in a browser's history could end the
session with it. That came with the mend for 30, which no longer counts the
sessions' own times for everyone. Where the clock is behind the newest post, a
code that was used was now as old as its session had got since. That left a
case out: see 57. (`cc2dc87`)

### The second changes, read again: the rest

**51. Eighteen lookups are too few with glibc.** With three name servers that
say nothing a lookup by glibc goes on for 28 seconds. One begun as its turn
ends, by a document that takes 19 seconds to come and names a host that never
answers, is still there in the turn after the next. So one place can hold three
lookups and not two, and six networks could keep the lookup of the ninth turn
from an app for some seconds. It would have cost that app something only if its
document had not been read for three days. There are three for each turn now.
The static builds have musl's lookup, which gives up after five seconds, and
never came to it. The test needs root, as that of 36 does, and is not in the
repository. It failed at 4f3ff35 and passed after. (`1383651`)

**52, 53. Rules that no test held.** 66776ac moved the reckoning of the time
into the rules, and the test of 14 with it. That the server asks those rules,
with what it remembers and with the clock behind, no test said: six changes to
it, three of which undo the mend for 14, went unnoticed. Of the other three
commits, four rules could be changed: a half for the quarter of the places,
uploads on their way out counted among the few, the page's hidden field asked
whether it is filled and not whom it names, and an app with a session refused
after a wait. Each has a test now. (`cc2dc87`, `1383651`)

**54. What was so before.** Four comments, one of them on the sign-in page's
own code, which still said that what others say is in quotation marks. And the
size of the program in docs/oauth.md, docs/targets.md and budgets.toml was that
of some commits before. (`cc2dc87`, `1383651`, and `0afefca`)

**55. This record.** In the draft, the test named for 14 was where it had been
before 66776ac, and it was said that test-runs.txt has a run of every finding's
test, where 4 and 29 have none.

### The third changes, read again

**56. A lost answer makes an old token good.** The mend for 49 timed the tokens
from before a refresh by when the session was last given any of them. If the
answer to the refresh is lost and the app asks again a minute later, the one
that went astray is one from before, given a minute ago, and the token that had
run out days before was good again beside it. In random lives of several apps
one was taken that was 37 hours old. The token an app had before is timed by
when the session was last given that one now. One that went astray is timed by
when it was last given any, since it may have come after all, only late. The
reader and the author each found it. (`6d6fadb`)

**57. A used code between two dates.** The mend for 50 asked the session's row
where the clock is behind the newest post. A board can also wake past that post
and before the sign-in, at the last hour it had written down, and there the
code was as new as ever. A used code is at least as old as its session has got
now, wherever the clock is, and as the time since the session was last given
anything. An app hardly used since the sign-in still says little of how old its
code is, and docs/oauth.md has that under what is not done. (`6d6fadb`)

**58. A test that could not fail.** One test ends a session while a large body
is parsed and sees that nothing is written. The session can also end just
between the last look and the write, so 1383651 had it try four times and be
content with one. Each try made its record at the same place. With the last
look taken out the first was written, the second was refused because a record
was there already, and the test passed. Each try has a place of its own now,
and the app has to be told that its session is over. (`7608fde`)

**59. Rules that no test held.** That a used code grows old while the server is
up, that the server says whether its clock is behind when it asks for a key,
and that a session forgotten among a thousand is not thought older than is
known. Each has a test. (`7608fde`, `cb3dde4`)

**60. Three tests on 32-bit ARM.** The author ran all of them as
`tools/test-arm.sh` does. Two of the three start their own program again and
did so without the emulator. One has strangers fill a list whose entries last a
minute, which took five minutes there. The server was not at fault in any.
(`7608fde`)

### The fourth changes, read again

**61. A date that comes round.** After 32, 49 and 56, a token older than the
one brought last was refused while it was dated ahead of the clock. In time the
clock gets to that date. Then nothing was ahead any more, the token had its 25
minutes still to come by its own date, and it was taken again: for half a
minute after a refresh, or for all of the 25 if the app refreshed often or the
server had just been started. In a session dated forty days ahead thirty
tokens, one a day for a month, were good again together.

The first mend refused every such token. That signs people out: a page that has
asked for several things at once when the clock is put right is told of each
that its token has run out, and the reference's client refreshes for each in
turn. The first of the new tokens is then still on its way when the third is
given, and an app that has one refused which it got a moment ago throws its
session away. With one of three held back that long it did so in 10 rounds of
10, and with answers late at random in 2 of 40, where before the mend it was
never. So the server remembers when it gave out a new generation, at two points
ten minutes apart or more. What it gave in the last ten minutes is taken, and
nothing from before the last two that it does not know to be younger than 25
minutes. A test plays 400 lives of an app against what was really given and
when. (`67b8720`)

**62. An app used all day.** docs/oauth.md had it that with the clock before
the sign-in a session gets older as its app refreshes, so that only one hardly
used could be ended by an old code. That is so if the last post is later than
the clock. If it is not, the session stands still until the clock comes to the
sign-in, and its code can be taken for new after every refresh. To count what
has gone by there would end sessions early that are dated ahead. The document
says it now. (`f7f079e`)

**63. A thief who comes first.** A code that comes twice in ten minutes ends
its session, as the first may have been a thief's. If the clock is put right
between the two, by more than that, the app's own is refused as old and the
thief stays. It takes the app's verifier as well, and an app that asked without
a proof. A comment said that it does no harm to take a code for older than it
is. That is mended, and docs/oauth.md has the rest under what is not done.
(`67b8720`, `f7f079e`)

**64. This record.** Among the eleven: which mend had brought in 50, how many
changes had undone the mend for 14, and that 36 was done with eighteen lookups.
Each is put right where it stood.

**65. What docs/oauth.md said.** That the account password is typed in one
place only, when `/account` asks for it too. An owner who went by that would
have taken their own server's page for a trap. And of tokens told 503, of what
on the page is cut to a length, of when a permission set is read again and of
how large one may be. (`f7f079e`)

**66. Two tests in an optimised build.** They end a session while a large body
is parsed, 40 ms after it is sent. Optimised, it is parsed in 15 to 20 ms and
written by then. They wait 10 ms now, and pass in both builds. It costs a
little: in the usual build, with the last look taken out, one of the two missed
it in 1 run of 20, where with 40 ms it never did. (`b963b42`)

### The mend for 61, read again

**67. What is given twice.** The server remembers when it gave out a new
generation, so that it can tell a token from a moment ago from one that ran out
days before. A refresh token that comes again within a minute gets the same
generation once more, and that was not noted. On a bad line it can go on for as
long as the answers are lost. After 17 minutes of it the token that arrived at
last was taken for an old one as soon as the app had refreshed twice more, and
the reference's client was signed out, five times of five. At cb3dde4 it was
not. Whatever is given is noted now, if ten minutes have gone by since the last
note. The author's test against what was really given had no such rows of lost
answers in it. It has them now, and fails without the mend. (`832ada6`)

**68. A store put back.** Its rows are at the generation they had when it was
copied, and what was given since is of a higher one. The server cannot tell the
newest of those, which has to be taken, from the others. In a session dated
ahead all of them have a date to come, so all are good for 25 minutes after
each start until the app refreshes. It was so before. Only someone who has such
a token and the app's key gets anything by it. The reader had a rule that would
refuse them. Whoever was to refute it found that it does nothing on the day the
clock comes to the session's date, so docs/oauth.md says it and the rule was
not taken. (`68822da`)

**69. A session forgotten.** For one that 1,024 others have pushed out of
memory nothing is known to be new, so a token from before two refreshes is
refused at any age. An account can have 200 sessions, so it would take six
accounts full of them, or more than 800 new sign-ins while one answer is on its
way. To take such tokens would undo the mend for 61. The comment says it now.
(`832ada6`)

**70. Two sentences.** That a token from before two refreshes is good for ten
minutes at the least is not so once the server is started again or its clock is
put right. And an old code can be taken for new only if nothing was posted
since the sign-in. (`832ada6`, `68822da`)

## What held

- **A thief without the key.** In 250 random lives of a session, someone who
  saw all that was sent and answered, and had the app's signing key but not
  the key its proofs are signed with, never got in and never signed the app
  out.
- **An app's request belongs to that app.** Opened or sent under another
  `client_id` it is refused. A `redirect_uri` one character off, another
  verifier, another key, a code brought twice and a form sent from another
  site are all refused.
- **The page says all that is given.** 200,000 lists of scopes made at
  random came to 892,363 rights, and each had its line.
- **Bad luck does not sign anyone out.** Answers lost, starts, copies put
  back, two tabs at once and the account's password changed with
  `--keep-sessions`, in any order: a client that does what the reference's does
  never threw its session away, but for 12, 30 and 31.
  1,840 random lives of a session with `@atproto/oauth-client-node` are among
  that, with a proxy's 502, the server killed before, during and after an
  answer, clocks that were behind, ahead and stepped, and copies up to eight
  days old. The last 280 of them were on the final code.
- **The rule for old tokens, once 67 was mended.** On paper, line by line: what
  the server gave in the last ten minutes is taken, and nothing older than 25
  minutes from before the last two. In 7,500 lives of a model that knew the
  truth, with restarts, steps of the clock, copies put back, full tables and
  long rows of lost answers, nothing broke it but what is told in 67 to 69. In
  4,000 of another model, made by whoever was to refute that, what was refused
  too early fell from 27,898 times to 13 with the mend, and each of the 13 was
  given in the very millisecond of a restart.
- **The store.** 400 upgrades and 300 changes of password were cut short with
  `kill -9`, and so were 150 servers under steady refreshing. Each left the
  old state or the new one whole. So did a power cut made up at each of 61
  points in a sign-in, a refresh and a revocation, over 500 different stores.
  With the disk full, refreshing fails and works again once there is room.
- **Secrets.** No password, code or token was found in the store, its log
  file, what the server writes out or a command line.
- **Writing.** A pushed request, the page, a wrong password and a refresh
  repeated within the minute write nothing. Allow writes 16,480 bytes, and an
  exchange and a refresh 4,120 each, with one sync apiece.
- **Clients.** Five that are not Bluesky's signed in, called, refreshed and,
  where they can, signed out: `@atcute/oauth-node-client` 3.2.0, `atproto`
  0.0.75 for Python, `requests_oauth2client` 1.8.0 as Bridgy uses it,
  haileyok/atproto-oauth-golang v0.0.3 and `openid-client` 6.9.1.
- **What was allowed is what is given.** In 672 made-up sign-ins an app's
  document and its permission sets changed between the request, the page, Allow
  and the exchange, and the server forgot them in between. 568 were let in,
  and each token had the scopes of the page that was allowed and no other.
- **Many apps at once.** Up to eight, some with keys, on one server whose clock
  stepped by seconds, days or to 1970: 360 lives, in which nothing but 48, 49
  and 50 went wrong. On the final code there were 270 more, and nothing went
  wrong in them.
- **Scopes beside the reference's.** 137 lists of scopes against 158
  requests, compared with `@atproto/oauth-scopes`: nothing was let through
  that the scope does not give and nothing refused that it does.
- **Services that misbehave.** 55 kinds of bad answer from a service behind
  `atproto-proxy`, cut off, wrong in length, compressed or very slow: each
  request was answered and the next one on the connection too.
- **Memory.** 64 connections each naming a new app whose document was as
  costly to read as could be made came to 3.9 MB, and seven rounds of
  everything OAuth does left nothing behind. With nothing asked, no thread
  wakes.

## What was not tried

- Anything over the internet: a real app's document, a real permission set
  from its publisher, real name servers, a relay.
- A board, an SD card, a real power cut. The tests were run as ARM only under
  emulation, which says nothing of speed. That run was of 832ada6, the last
  commit that changed the program: 236 test programs each for 32-bit and
  64-bit, 1,147 tests passed on both, none failed and 4 ignored.
- Firefox, Safari, a phone, a screen reader.
- IPv6, which the machine used does not have.
- Against `tools/compare-moving.sh`, an account with OAuth sessions moving
  between this server and the reference PDS.
- 69 on the whole server, which would take more than a thousand sign-ins. It is
  shown by the rules alone.
- The clock put right in the moment between a refresh and the request that
  brings its token.
- A machine that is suspended and woken. The time since the start may stand
  still meanwhile, and what is timed by it would then seem younger than it is.

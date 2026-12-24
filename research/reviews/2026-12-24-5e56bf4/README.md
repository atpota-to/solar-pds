# Review of 5e56bf4 and what came of it: spaces

Reviewed at 5e56bf4, and what was changed for it at a5f2ab8, at b69214c and
9614d72, at af41e5f and d29d0ac, at 8b8ea6b, at 22fcde0, at 95ab5a5, at 150f30d,
at 15ae9e4, at 73cbde0, at fdc8749 and at 8b3b978, with the last of it mended at
f91b9e4, against docs/spaces.md, docs/identity.md, docs/store.md,
docs/server.md, docs/oauth.md, proposal 0016 on permissioned data and the
reference's packages from npm. The code: crates/space, the parts of
crates/store, crates/server, crates/oauth and crates/fetch that have to do with
spaces, and `spaces`, `move-in` and `move-out` in crates/cli. Every reviewer was
an AI agent, as the authors were. No person has read this code yet.

Eight read all of it at first, each with one way of looking and a worktree of
their own: a stranger, somebody who may read and wants more, an app that lies,
the store across crashes and upgrades, moving between servers, what others are
told and when, this server beside the reference, and whether the docs and the
tests are true. They reported 43 things, which are 38 here (1 to 38).

Eight more read only what had been changed for those. They reported 39 things,
38 here (39 to 76), and many had come in with the changes or had been half
mended by them. The worst were all of moving: what somebody had deleted at the
old server could be live again after the move home. What the store remembers of
that was built anew for it, in place of one more mend.

Nine read what had been changed for those, five of them the doors and what
others are told, four of them the new way of moving. They reported 38 things, 33
here (77 to 109).

Five read what had been changed for those, one of them all the documents beside
the code. They reported 14 things (110 to 123). Nine were mended, in the program
or in the documents alone. Of the other five what was said was true and the mend
that was proposed was worse, or would have cost more than it was worth, so what
the program does is written down as it is (110 to 113, 116).

Two read what had been changed for those, one the code and one the documents,
and reported 7 things, 6 here (124 to 129). After that only what the mends had
changed in `move-in` was read again, some hundred lines each time: by one reader
(130 to 132), by one more (133 to 138), by two at a time (139 to 146, 147 to
153, 154 to 157), and by one each at the end (158 to 160, 161 and 162).

In the first rounds what was reported went to another agent, who first tried to
refute it: ran its test, read the proposal and the reference, and only then
mended it or had it mended. In the later ones, from 133 on at the latest, the
author did that alone, with the readers' tests to go by, and each mend went to a
new reader. A few things did not stand or stood as less than was said. They are
not in the table, or are there as what they were found to be.

## Summary

In twelve rounds nobody found a way for a stranger to read a space, or for
anybody to write as somebody else. The nearest was somebody let in at the right
door and at the wrong time: a member who came in when a space had been moved, or
was made anew, could read what its owner had deleted before that (19, 64, 91,
95, 114). What strangers and lying apps could do was to be in the way: hold
turns, places and notices that members needed (1 to 4, 7, 39, 40, 77).

Moving was the weakest part from the first round to the last, and has more than
half of what was found. No kill and no full disk lost anything that had been
acknowledged. What went wrong was what the program believed: that what is here
is the newer, that the other server has it, that the account is deactivated
there. One such belief would have cost public posts (99). It was as old as
`move-out` itself.

Nearly each round found faults that the changes of the round before had brought
in, and one change of the second round was worse than what it mended and was
taken back in the third (43, 79 to 81). From the fourth on what was found was
small in number, and nearly all of it had to do with moves that stop half way
and with copies that are put back. It was not all small in what it could do: a
mend of the fifth had a mistyped password print a command that could have given
somebody else a hold on the identity of whoever pasted it (131). That is a
reason to think that there is more to find there.

What is held and what is not is set down at the end. The four things that matter
most to whoever wants to use this: no real app has been used with it, nothing
has gone over the internet, it has not run on a board, and no person has read
the code.

test-runs.txt has the reviewers' tests on the program as each of them found it,
292 of which failed and 195 did not, and the same tests now. Every finding that
names a reviewer's test has at least one that failed there. The others are:

- 14 and 15, whose tests stand beside the code and were written with the mend.
- 37, 88, 109 and 120 to 123, which are of words and have no test.
- 38, which is of rules that held and that no test held. Its tests pass there as
  well.

Some tests ask now for something else than their reader did. Those of 110 to
113, 116, 127 and 128 hold what is written of these, so they were turned round.
Where a later rule took the place of an earlier one, as with names (133 to 146),
with `--replace-space` (146, 148, 154, 155) and with a space that has no repo in
it (162), the tests of the earlier one were changed to go by it, and say so.
test-runs.txt has each as it was found, and as it is.

| # | severity | finding | sure | test |
| --- | --- | --- | --- | --- |
| 1 | medium | a stranger can fill the list of used tokens, and every member is then refused a credential | sure | server-review31_stranger_one_time_tokens.rs, server-review31_reader_tokens_fill_up.rs |
| 2 | medium | one stranger, or ordinary use, can use up the notices of an hour that all writers from elsewhere share | sure | server-review31_notifier_crowd.rs, server-review31_reader_writer_shut_out.rs, server-review31_stranger_notices_shut_out.rs |
| 3 | medium | thirty writes from one large server keep all of its people out of a space that an app manages | sure | server-review31_stranger_same_server.rs |
| 4 | medium | a stranger with a few slow servers holds every turn to ask other servers | sure | server-review31_stranger_slow_turns.rs |
| 5 | medium | two forged signatures tell a stranger who has been reading here | sure | server-review31_stranger_who_is_known.rs |
| 6 | medium | whoever has a key that its owner has changed is believed for a day in place of ten minutes | sure | server-review31_reader_stale_key.rs |
| 7 | low | a stranger can take all 64 places of those who are told of a space open to anybody | sure | server-review31_stranger_listeners_full.rs |
| 8 | low | a credential that was taken back opens the repo of somebody who had written nothing yet when word of it came | sure | server-review31_reader_revoked_before_first_write.rs |
| 9 | low | an app that lists a key but signs in without one is told that its key is not its key | sure | server-review31_fidelity_attestation_keys.rs |
| 10 | low | word of a write that comes near the end of a move is answered with a yes and thrown away | sure | server-review31_moving_word.rs |
| 11 | medium | whoever cannot be reached just after a start is not asked again what was missed | sure | server-review31_notifier_night.rs |
| 12 | medium | what a neighbour writes in the space of somebody who is only half here never leaves this server | sure | cli-review31_moving_neighbours.rs |
| 13 | low | word for a server that answers at once waits behind all that is owed to two slow ones | sure | server-review31_notifier_queue.rs |
| 14 | low | after one lost answer nothing is told to a space's host for up to a minute | sure | hosts_tests.rs and desk_tests.rs in crates/server |
| 15 | low | a service that misses one answer is told of nothing for ten minutes and more | sure | round_tests.rs in crates/server |
| 16 | low | whoever leaves a group and comes back is answered before the group's host has been told | sure | server-review31_notifier_again.rs |
| 17 | low | after every start every host is told again of what it has heard already | sure | server-review31_truth_told_at_every_start.rs |
| 18 | low | each public write reads every repo in every space to see that nothing is owed | sure | store-review31_truth_owed.rs, store-review31_store_owed_scan.rs |
| 19 | medium | what somebody deleted after moving away is back when they come home, for whoever is let in then | sure | cli-review31_moving_home_again.rs |
| 20 | medium | finishing a move-out that was cut short can delete a space made since at the new server | sure | cli-review31_moving_again.rs |
| 21 | medium | what `move-out --without-spaces` says stays here is replaced without a word on the way home | sure | cli-review31_moving_home_again.rs |
| 22 | medium | the second command that move-in prints leaves out the recovery key given to the first | sure | cli-review31_moving_finish.rs |
| 23 | low | a move-out that was overtaken by another makes the account active here though it has moved | sure | cli-review31_moving_again.rs |
| 24 | low | a space deleted at the new server holds the others here for good | sure | cli-review31_moving_again.rs |
| 25 | low | a move-out cannot be finished as it says if the new server goes by another address | sure | cli-review31_moving_finish.rs |
| 26 | low | an account that a killed move-out left deactivated is not said to be so by the next run | sure | cli-review31_moving_finish.rs |
| 27 | low | a move-in that is made looks as if it had failed if the old server will not deactivate the account | sure | cli-review31_moving_finish.rs |
| 28 | low | an empty space deleted at the old server between the two runs is live here | sure | cli-review31_moving_home_again.rs |
| 29 | low | one record nested more than 32 deep keeps a whole repo from being brought, and the reason given is not so | sure | server-review31_fidelity_deep_record.rs |
| 30 | medium | pictures of private spaces are in files that every user of the machine can read | sure | store-blob_folders.rs, cli-review31_moving_pictures.rs |
| 31 | medium | an archive that is refused is read whole with the store in hand, and everybody waits | sure, seen to take 5.8 s | server-review31_store_refused_archive_holds_the_store.rs |
| 32 | low | an app that the page says reads what you put there is told as well who is in your spaces | sure | server-review31_app_who_is_in_it.rs |
| 33 | low | an archive gets past the refusal of an account that is switched off, or has no spaces yet | sure | server-review31_app_brings_a_space_not_on.rs |
| 34 | low | an app let in to one kind of space can have every other app's upload refused | sure | server-review31_app_a_size_that_is_not_so.rs |
| 35 | low | no warning is given of an app that asks for every space of everybody, once it names a key | sure | oauth-review31_fidelity_every_space_warning.rs |
| 36 | low | three documents said that this server has no spaces | sure | server-review31_truth_docs.rs |
| 37 | low | a comment says less of whom a token is for than what is given | sure | none, it is a comment |
| 38 | low | 31 of 492 breaks made in the code for spaces were noticed by no test | sure | the 28 tests named review31_truth_* |
| 39 | medium | one person whom an app has put out holds every turn there is to ask that app, and its writers are refused | sure | server-review32_crowd_turns.rs |
| 40 | medium | one slow app and one stranger shut people out of the spaces of every other app | sure | server-review32_crowd_turns.rs |
| 41 | medium | five accounts of one large server stop word of every newcomer of that server, for every space here, for an hour | sure | server-review32_crowd_notices.rs |
| 42 | low | strangers who wait leave those who are known too few places to wait in | sure | server-review32_crowd_turns.rs |
| 43 | low | a registration that a member has renewed still gives way as that of the stranger who made it | sure | store-review32_crowd_renewed_by_a_member.rs |
| 44 | low | of more than 200 credentials taken back ahead the oldest are forgotten, though each was answered 200 | sure | server-review32_leaks_taken_back.rs |
| 45 | low | a stranger with a slow server has an app refused to everybody for up to 40 seconds | sure | server-review32_leaks_apps.rs |
| 46 | low | whoever wrote in a space that was closed to them learns by counting that it is still here | sure | server-review32_leaks_room.rs |
| 47 | low | a picture that a command run as root brings cannot be read by a server that runs as somebody else | sure | store-review32_pages_files.rs |
| 48 | low | docs/oauth.md says that an app can change nothing in an account that is switched off, and it can change the preferences and add files | sure | server-review32_pages_switched_off.rs |
| 49 | medium | a week without power counts as a week of trying, and one failed try after it has the host given up on | sure | server-review32_queue_away.rs |
| 50 | low | word that is owed is left lying when the sixteenth job for a server ends while a question for it waits | sure | server-review32_queue_stuck.rs, server-review32_queue_model.rs |
| 51 | low | one failed look-up of a host's DID silences the next minute, and shuts that host's account out here | sure | server-review32_queue_lookup.rs |
| 52 | low | after a nap a quick server waits for all that have failed the whole night | sure | server-review32_queue_model.rs |
| 53 | low | one lost answer after a nap has all writers of that server above 128 forgotten | sure | server-review32_queue_model.rs |
| 54 | low | a clock that is wrong for a few minutes, at either server, loses word of a write until that person writes again | sure | cli-review32_chaos_clock.rs |
| 55 | low | after a move in, a neighbour's last write can be missing from the list of writers until they write again | sure | store-review32_owed_moves.rs |
| 56 | low | somebody who was taken out of the list of writers before a move is in it again after it | sure | store-review32_owed_moves.rs |
| 57 | low | an answer that could not be written down still counts after the space has moved here, and that write is never judged | sure | store-review32_owed_moves.rs |
| 58 | low | what a neighbour writes between the last look at the old server and the end of a move is told to the old one alone | sure | cli-review32_chaos_moving.rs |
| 59 | low | of those on a list who were never heard of, the same 64 are asked after every start | sure | store-review32_owed_unheard.rs |
| 60 | low | a store made by an early commit of this branch never gets the two indexes of what is owed | sure | store-review32_owed_old_store.rs |
| 61 | medium | a space that the old server's list leaves out is deleted here, without being asked for by its name | sure | cli-review32_home_unasked.rs |
| 62 | medium | what a move brought that was then given up is cleared or replaced on the word of any later server | sure | cli-review32_home_given_up.rs |
| 63 | medium | going back to a server replaces or deletes what was left there on purpose | sure | cli-review32_home_back_again.rs, cli-review32_leave_what_stayed_there.rs |
| 64 | medium | a space made anew under an old name has the records from before in it, and whoever is let in reads them | sure | cli-review32_home_made_again.rs |
| 65 | low | a space that was emptied at one of two servers is full again, or stays full, without a question | sure | cli-review32_home_emptied.rs |
| 66 | low | a move-out that is finished without its flag takes what it never sent for what went along | sure | cli-review32_home_again.rs |
| 67 | low | the last run of move-in leaves things that were deleted live here without a word | sure | cli-review32_home_again.rs |
| 68 | low | two sentences that move-in prints are not so | sure | cli-review32_home_words.rs |
| 69 | medium | a run of move-out that stops early does not say that the account is active nowhere | sure | cli-review32_leave_words.rs |
| 70 | low | a move-out whose pictures take longer to send than a session lasts can never be made | sure | cli-review32_leave_no_way_on.rs |
| 71 | low | an account made active here, as the command offers, cannot be moved or put right by what move-out says next | sure | cli-review32_leave_no_way_on.rs |
| 72 | low | a move-in that the directory has taken cannot be finished while the old server does not answer | sure | cli-review32_leave_no_way_on.rs |
| 73 | low | the steps for putting a copy back leave out an account that has moved away since | sure | cli-review32_leave_no_way_on.rs |
| 74 | low | what is written here between two runs of move-out stays behind without a word | sure | cli-review32_leave_no_way_on.rs |
| 75 | low | three more sentences that the moves print are not so | sure | cli-review32_leave_words.rs |
| 76 | medium | somebody who has written nothing in public since they came here cannot be moved on, and their newest commit is signed by the server they left | sure | cli-review32_chaos_twice.rs |
| 77 | low | one of a person's apps that keeps asking, or whose address hangs, shuts out their other apps for some minutes | sure | server-review33_turns_two_apps.rs |
| 78 | medium | a command run as root follows a link that the server's user laid, and makes a file of that user's in a folder of root's | sure | store-review33_keys_files.rs |
| 79 | medium | one person with five services in a space has one of them refused to everybody, for as long as they go on | sure | store-review33_keys_taken_over.rs, server-review33_keys_let_in.rs |
| 80 | low | whoever has tried four apps in a space is refused a fifth for as long as others use the four | sure | store-review33_keys_taken_over.rs, server-review33_keys_let_in.rs |
| 81 | low | a member is answered 500 where a stranger is let in, while the disk takes no writes | sure | server-review33_keys_let_in.rs |
| 82 | low | docs/store.md says that a command gives every folder and picture to the server's user, and it gives those that it makes | sure | store-review33_keys_files.rs |
| 83 | low | a registration that was renewed is taken for lapsed if word of a deletion failed once and the space was made again | sure | store-review33_between_renewal.rs, store-review33_keys_taken_over.rs |
| 84 | low | whoever was taken out of a space here is a writer again when the space comes home | sure | store-review33_written_taken_out.rs, cli-review33_written_home.rs |
| 85 | low | the docs do not say that days without power count towards giving a host up once the first hour is over | sure | server-review33_desk_days.rs |
| 86 | low | the docs do not say how often a host that believes nobody is told | sure | server-review33_desk_days.rs |
| 87 | low | the docs say that a host is left alone after a week, and one that is owed much is tried for about two | sure | server-review33_desk_days.rs |
| 88 | low | the docs say that a 403 is a host's last word on a write, and it is asked once more | sure | none, a sentence |
| 89 | low | what a command brings while the server runs is told late, or with the next write, if it has to wait at first | sure | server-review33_judge_unpoked.rs |
| 90 | medium | what is deleted, or who is taken out, after a move out that stopped is back at the new server when it is made again | sure | cli-review33_record_taken_back.rs |
| 91 | medium | a space that is left behind after a failed copy lives here with the other server's members and the old records | sure | cli-review33_record_settings_first.rs, cli-review33_record_half.rs |
| 92 | medium | a space that was deleted here and let go of comes home live and empty, and what the other server has does not come | sure | cli-review33_record_deleted_here.rs |
| 93 | low | a record that was deleted at a third server is back when the account comes home | sure | cli-review33_record_taken_back.rs |
| 94 | low | the docs say that a writer who was taken out stays out, and where another server or an app gives the copy they do not | sure | store-review33_record_since.rs |
| 95 | medium | whoever is let in to a space while a move is finished can read here what its owner had deleted before that | sure | cli-review33_wayin_let_in.rs |
| 96 | medium | a move that stops after the directory has changed says neither that, nor that the account is not active here, nor what to do | sure | cli-review33_wayin_last_look.rs |
| 97 | low | a space that is here is said not to be here if it cannot be looked at once more | sure | cli-review33_wayin_last_look.rs |
| 98 | low | a code that is spent or too old ends in "Token is invalid", with no way to a new one | sure | cli-review33_wayin_code.rs |
| 99 | medium | move-out replaces the public repo of an account that is still active at the new server, and says that it is deactivated there | sure | cli-review33_wayout_posts_there.rs, cli-review33_words_printed.rs |
| 100 | low | what others here wrote in a space that is left behind is not told to where the space is now | sure | cli-review33_wayout_left_behind.rs |
| 101 | medium | the move that docs/power.md has made once more after a copy was put back never ends well, and what it says is not so | sure | cli-review33_wayout_put_back.rs, cli-review33_words_put_back.rs |
| 102 | low | for ten minutes after somebody came home and went on, others' writes are told to the server they lived at before | sure | server-review33_wayout_former_home.rs |
| 103 | medium | the question which of two copies of a space is to stay cannot be answered from what is printed, and part of it is not so | sure | cli-review33_wayout_question.rs, cli-review33_words_asked.rs, cli-review33_record_taken_back.rs |
| 104 | low | when the new server refuses one space, no way is named but to leave all of them behind | sure | cli-review33_wayout_one_refused.rs |
| 105 | medium | move-in says that the old server has "something else" of a space where it has nothing, and what it offers deletes all that is here | sure | cli-review33_words_asked.rs |
| 106 | medium | an account that came after the copy that was put back is sent from one command to the next, and is active nowhere | sure | cli-review33_words_put_back.rs |
| 107 | low | spaces that are the same at both servers are said never to have gone to the new one | sure | cli-review33_words_put_back.rs |
| 108 | low | "run `solarpds wake` first" is printed without the store, and gives the usage text when it is run | sure | cli-review33_words_printed.rs |
| 109 | low | docs/store.md says that a commit with this server's key is still to come for whoever moves in | sure | none, a sentence |
| 110 | low | two people who are known in a space can keep a third from being let in with a new app, for as long as a crowd of strangers and they go on | in part | server-review34_doors_turns.rs, server-review34_doors_many_networks.rs |
| 111 | low | a command run as root, or a server that is root on somebody else's store, refuses a link that root made, and docs/store.md says that a server follows any | in part | store-review34_doors_links.rs |
| 112 | low | whoever was taken out at another server is a writer again once the keeper moves on from here | in part | cli-review34_word_out_again.rs |
| 113 | low | whoever was taken out at another server is a writer again when an app or `move-out` brings the space home | in part | cli-review34_word_out_again.rs |
| 114 | medium | when the new server takes a space's members and refuses its records, and the space is then left, whoever was let in here since can read there what had been deleted here | sure | cli-review34_keep_let_in_there.rs |
| 115 | low | the same here when the disk has no room for the records, and what was written only here can later be replaced without a question | sure | cli-review34_keep_no_room_for_both.rs |
| 116 | low | whoever was taken out at another server is a writer again at home if the server here was stopped for the move | sure | cli-review34_keep_taken_out_there.rs |
| 117 | medium | after `spaces renew` the question which copy is to stay gives the day of the renewal as that of the last change | sure | cli-review34_owner_put_back.rs |
| 118 | medium | an account that was away when a copy was made is active nowhere once that copy is put back, and no way on is named | sure | cli-review34_owner_put_back.rs |
| 119 | low | "run `solarpds wake`" is printed without the store in one more place | sure | cli-review34_owner_wake.rs |
| 120 | medium | no document says how a copy of the store is made, and the README says that it is a copy of one file | sure | none, a section |
| 121 | low | docs/server.md says that a move that was cut off cannot be finished by running it again, and it can | sure | none, sentences |
| 122 | low | docs/identity.md describes moves between two of this program, which cannot be made yet | sure | none, sentences |
| 123 | low | docs/store.md counts the tables for spaces wrong, and docs/spaces.md says what happens when there is too much of something in a way that few could follow | sure | none, sentences |
| 124 | medium | where a copy that is put back has no key for spaces and the directory names one, whoever is active nowhere is still sent to an `activate` that refuses them | sure | cli-review35_code_no_key_in_copy.rs |
| 125 | low | a move that stopped after a space's members had come gives its records that day, where the space publishes who is in it, and a later question takes that for the day of a change | sure | cli-review35_code_half_day.rs |
| 126 | medium | the same person is told nothing but that signing in was refused, if the other server has the account no more or is gone | sure | cli-review35_code_gone_there.rs, cli-review35_docs_other_server_gone.rs |
| 127 | low | that new members can read old records is said when a run stops, and not again when the space is then left, if nothing was known here of that space there | sure | cli-review35_code_what_was_begun.rs |
| 128 | medium | the steps for after a copy is put back have whoever went away and came home since move away once more, which replaces what they posted there | sure | cli-review35_docs_went_and_came_home.rs |
| 129 | low | a `wind-down` that root ran leaves a file that keeps the server's own user from `wind-down` and `wake` | sure | cli-review35_docs_copy_by_root.rs |
| 130 | medium | when the old server does not answer, the first run prints a command that finishes the move without it, and does not say what is lost by that | sure | cli-review36_only_asleep.rs |
| 131 | medium | a mistyped password prints a command with the name of whoever mistyped it and the recovery key of somebody else here whose move is not finished, who could change that person's identity from then on | sure | cli-review36_somebody_elses_move.rs |
| 132 | medium | the second run, while the old server is silent, makes somebody else active here whose move is not finished, whatever name was given | sure | cli-review36_somebody_elses_move.rs |
| 133 | medium | a name in the directory, which its owner can choose, is enough for a newcomer's second run to make somebody else active here, or to give them the newcomer's name | sure | cli-review37_name_of_a_newcomer.rs |
| 134 | medium | whoever ran the printed command with the wrong password and begins again with the right one is sent to `activate`, without what they have in spaces at the other server | sure | cli-review37_wrong_password_first.rs |
| 135 | medium | with the address of another server that answers, what is printed leads to `activate` and does not say that the address may be wrong | sure | cli-review37_address_of_another_server.rs |
| 136 | medium | an old server that gives a session for another account has the rotation key of somebody else put into the newcomer's identity | sure | cli-review37_session_of_another.rs |
| 137 | low | whoever has put their rotation keys in another order is sent from one run to the other and back, and stays active nowhere | sure | cli-review37_keys_in_her_order.rs |
| 138 | low | whoever gives an e-mail address is told of no way on if a second move here is not finished | sure | cli-review37_address_and_two.rs |
| 139 | medium | an old server that puts a rotation key of its own into the identity has its way: the next run finishes the move and does not say so | sure | cli-review38_keys_of_the_old_server.rs |
| 140 | medium | an e-mail address or an older name in the directory still lets somebody else be made active, or be offered for it, in place of the one who is asking | sure | cli-review38_who_is_acted_on.rs, cli-review38_name_signed_in_by.rs |
| 141 | medium | whoever came here twice and gives the address of the first server is told that this finishes the move, and leaves behind what they have at the last one | sure | cli-review38_first_server.rs, cli-review38_server_before_last.rs |
| 142 | medium | whoever is sent to `activate`, since the account at the other server is deleted, is not told that their own space is not here and what an app then deletes | sure | cli-review38_space_not_here.rs |
| 143 | low | whoever has the name that somebody who left still has in the directory is told of no way on | sure | cli-review38_who_is_acted_on.rs |
| 144 | low | "run this same command again with the right address" finishes the move at once if that server is asleep just then | sure | cli-review38_right_address_asleep.rs |
| 145 | low | of the two commands that are printed, `activate` leaves the account active at the old server as well, and does not say so | sure | cli-review38_either_command.rs |
| 146 | low | `--replace-space` is taken and does nothing where a move is finished | sure | cli-review38_replace_space.rs |
| 147 | medium | whoever came home from a server with two addresses, and has no account there any more, is told to run the same command again for ever | sure | cli-review39_one_server_by_two_names.rs |
| 148 | medium | with `--replace-space` the command that finishes a move has an old copy take the place of a space that they have lived in here since | sure | cli-review39_replace_space_again.rs |
| 149 | medium | an old server that puts a rotation key of its own into the identity and lets nobody in afterwards is still not named | sure | cli-review39_keys_where_refused.rs |
| 150 | low | the command that goes on with the last server has what was said of spaces at another one, and leaves behind what it is for | sure | cli-review39_words_of_an_older_move.rs |
| 151 | low | the second run goes on with whomever the old server names by then, also with somebody who was deactivated here on purpose | sure | cli-review39_session_by_name.rs |
| 152 | low | a newcomer is offered somebody else's account that goes by their name, and is not told that it lives here | sure | cli-review39_another_by_her_name.rs |
| 153 | low | whoever came by two servers and gives the address of the first is not told that they are active at the second still | sure | cli-review39_came_by_two_servers.rs |
| 154 | low | the command that goes on with the last server has none of `--leave-space`, `--without-spaces` and `--replace-space`, and does not say so: a space that was to stay as it is here is overwritten | sure | cli-review40_words_not_taken_along.rs, cli-review40_choice_behind_a_door.rs |
| 155 | low | after a mistyped password, or while the old server is asleep, `--replace-space` is left out of what is printed without a word, or with one that is not so | sure | cli-review40_replace_space_left_out.rs, cli-review40_marked_by_a_refused_run.rs |
| 156 | low | a second run that stops for somebody who was deactivated here on purpose prints the command that lets them in, and does not say that they may live here | sure | cli-review40_who_is_led_to_whom.rs |
| 157 | low | whoever came by two servers and gives the address of the first, which does not let them in, is not told that they are active at the second still | sure | cli-review40_first_of_two_is_no_help.rs |
| 158 | medium | what is said to bring what `--replace-space` named, `move-out` and then `move-in`, puts an older public repo in the place of the later one | sure | cli-review41_what_is_said_to_bring_it.rs |
| 159 | low | where there is no account at the other server any more, the same way makes an empty one there and then deletes the space here | sure | cli-review41_what_is_said_to_bring_it.rs |
| 160 | low | "what the other server has stays there" is said also where all of it is here already, and what was written here since goes if it is fetched | sure | cli-review41_what_is_said_to_bring_it.rs |
| 161 | low | the documents say of the two moves that bring the other server's copy what they cost in posts, and not that the preferences there go the same way | sure | cli-review42_preferences_on_the_two_moves.rs |
| 162 | low | a server that is put back to a copy from before the first record in a space: `move-in` deletes what is here, and `move-out` leaves it behind, unasked | sure | cli-review42_nothing_written_yet_in_the_copy.rs |

The tests are in `crates/*/tests/`, without the crate's name in front, and some
beside the code, in `crates/server/src/space/`, in `notifier/` below that, in
`crates/server/src/oauth/` and in `crates/cli/src/moving/`.

## What was done for each

### The first round: strangers, and what they can learn

**1. Used tokens.** A delegation token may be shown once, so the server keeps
the ids it has seen. It kept them before it knew whether the token opened
anything, in one list of 4,096 for everybody. A stranger with some thirty DIDs
filled it, and every member was told to come again later. An id is kept now once
a credential has been given for it, and those who are known in a space have a
list of their own, which strangers cannot fill. (`d62b2c9`)

**2. Notices.** Word of a write was counted by space and for the whole server,
600 and 3,000 an hour, and writers who are on no list shared that with
strangers. So one busy evening in an open space, or one person who meant harm,
silenced everybody else for the rest of each hour. Whoever has written in the
space before is counted by themselves now, and strangers by person, by network
and by space. (`a09f77b`; see 41)

**3, 4. Turns to ask others.** This server asks others only so many things at a
time. Asking the app that manages a space took a turn of the network the writer
came from, and all of a large server's people are one network: thirty writes
used them up. And a few servers that answer slowly could hold all four turns
there were. Apps are asked in turns of their own now, and one of the others is
kept for people who are known. (`9b25588`; see 39, 40, 42)

**5, 6. Whose document is at hand.** To see whether a signature is good the
server needs the DID document of whoever made it. For somebody whose document it
had read lately a forged signature was refused at once, and for anybody else
only after a look at the directory. Two forged tokens told the two apart, and so
who had been reading here. The look-ups are the same now. And whoever had used
up their own network's look-ups was judged by an old document for up to a day,
with the key that its owner had just changed. They are told to wait instead.
(`a1874a2`)

**7. Places to listen.** A space tells 64 services at the most of what is new in
it. In a space that anybody may read a stranger could take every one, and the
app of a member was then given no credential at all. A stranger's place goes to
somebody known when all are taken. (`168c99b`; see 43)

**8. Taken back too early.** Word that a credential is taken back was thrown
away if the account it came to had no repo in that space, and the credential
then opened the repo made a moment later. Such ids are remembered for as long as
a credential can last. (`25aae3d`; see 44)

**9. Keys of an app that signs in without one.** The reference takes an
attestation made with a key that such an app lists. This server did not look at
the list. (`162f7b6`)

**10. Word at the end of a move.** It is answered 503 while the account whose
space it is of is not active here, so that it comes again to the right server.
(`6349045`)

### The first round: what others are told, and when

**11. What was missed.** A server that starts asks the writers of its spaces
whether they have written meanwhile. It asked each of them once, a moment after
the start, when the network of a small box may not be there yet. Those who did
not answer are asked again for a day, and people on a list who were never heard
of are asked too. (`39ef469`, `bc0eaf9`, `f5d5ecb`, `f88f382`; see 53, 59)

**12. A neighbour's writes.** Two people have accounts here, and one is half
moved in, or has left without their spaces. What the other wrote in that one's
space was taken for judged, because the space's rows were in this store, and was
told to nobody. This server judges a space only while its authority is active
here. (`22c820f`; see 55 to 58)

**13 to 17. Order and waiting.** One hand is kept for servers that answer. After
one failure what is new is tried again in two seconds. A service that misses one
answer is told of the next. Whoever comes back to a space waits until its host
has been told, as whoever is new does. What hosts have heard is written down
after a start. (`9418ab5`, `5867c6a`, `0b5eb5d`, `7445749`, `41fd8c5`)

**18. Whether anything is owed.** Two indexes hold only what is owed, so with
nothing owed the look costs the same however many repos there are. (`47b4da2`;
see 60)

### The first round: moving house

**19 to 28.** Ten things, most of one kind: the commands worked out from what
they found here and there what had been carried between the two, and were wrong
where an account had left and come back, or a run had been cut short. They were
mended one by one (`9d9e9f6`, `f7bb3ea`, `1d0ae8d`, `979e627`, `5d96718`,
`5f9e55f`, `631be0a`). One of those mends would have deleted the space of a
neighbour, somebody else with an account on the same server, when one of its
writers moved in. The comparison with the reference caught it before the work
was joined (`0567fe3`). The second reading found that the ground itself was bad,
and it was built anew: see 61 to 67.

**29. A record nested too deeply.** The limit of 32 stands. The refusal names
the record and says why, and `move-in` says what can be done. (`24c51b9`)

### The first round: files, the page and what is written

**30. Pictures.** The folder of blobs was open to every user of the machine. It
is its owner's alone now, also in a store that is there already. (`cba83e4`; see
47)

**31. A refused archive.** The rest of a body has to be read before the answer
can be sent. That was done with the store in hand. (`d10e054`, `b4fef72`)

**32, 33, 35. The page.** It says that an app sees who is in a space, that one
can bring a copy into an account that is switched off, and it warns of an app
that asks for everybody's spaces however that is written. An archive is refused
for an account that has no spaces yet, as every other write is. (`fc78d55`,
`04605b0`, `b4fef72`, `1dcf681`)

**34. The size of a file.** A record in a space may say what it likes of a file
that is not here yet. Its size and type were held against whoever uploaded that
file next. They no longer are. (`fe648be`)

**36 to 38. Docs and tests.** The three documents were put right while the
review was going on. Of 492 small breaks made on purpose in the code, 31 were
noticed by no test, though somebody would have been harmed. There are 28 tests
more. (`a6136bf`)

### The second round: strangers, and what they can learn

**39, 40, 42. Turns, once more.** The turns of 3 and 4 had an end for strangers
and none for one person who is known. Somebody whom an app had put out, or who
only had an account here, could ask about that app over and over and hold all of
its turns. And all apps together had an end that one slow one could use up.
There is one rule now for turns and for places to wait in: an end to all of
them, one lower for strangers together, and one lower still for one person or
one network. (`f8bb5f6`)

**41, 46. Counting notices.** The notices of strangers were counted by network
for all spaces together, so what was sent about one space took room from every
other. They are counted by network and space. Whoever wrote in a space before it
was closed to them had a writer's room there and could tell by it that the space
still is. They have a stranger's now. (`96c2227`)

**43. Whose registration it is.** A service that a stranger brought and a member
goes on using counted as the stranger's, and went first when places ran out. The
member took it over. (`f0abee0`; taken back in the third round, since it did
more harm than what it mended: see 79 to 81)

**44. Taken back ahead.** Credentials can be taken back before anybody has shown
them here. The list is short, and an authority that sent more than 200 heard yes
to each while its first were dropped. What does not fit is refused now, and can
be sent again. (`4f24fe2`)

**45. An app that is slow to be asked about.** When the time for a look-up had
gone to a stranger's slow server, the failure was remembered against the app and
everybody was refused it. A failure is remembered now only if there was time
enough for it. (`598ce75`)

### The second round: what others are told

**49, 52 to 54. Giving up, and waiting.** A host is given up on after seven days
and eight tries. The days in which this box was dark counted too. Nobody is
given up on in the first hour after a start. What has failed before shares one
hand, so that quick servers have the others. A single lost answer is waited out
before the rest of a server's writers are passed over. And a 401 means that the
other server did not believe who was speaking, as it does not when a clock is
wrong, so it is told again. (`2092bc1`, `1d8061f`, `2e53be6`, `109e93b`)

**50, 51. Two ways to be forgotten.** The desk took a waiting question for word
that is owed, and ended with no timer set. And a look-up that failed on this
server's own errand was remembered against the person it was about. (`b991cb0`,
`408ce10`)

**55 to 58. A move while others write.** Whoever takes a space along copies its
list of writers. What the old server heard after the copy was in no copy, and
what it had thrown out came back by word of something older. The store keeps
from when on something may be missing, and judges what was written since when
the account becomes active. The list is copied once more at the last moment.
What hosts have heard is written down at once and no longer kept in memory for a
while. (`79003a4`, `a862be2`, `8eb8357`)

**59, 60. Who is asked, and old stores.** Those who were never heard of are
drawn by lot. A store that lacks a table or an index for spaces gets it when it
is opened. (`38209d1`, `78a4160`)

### The second round: moving house

**61 to 67. A record in the place of guesses.** The first round had left marks
on rows, from which the commands worked out what had come from where. A mark did
not say from which server, and it was wrong as soon as somebody went to a third
one, gave a move up, or left something behind on purpose. The store has a row
now for each account and space: with which server it was last the same, and what
stood at both. Both commands go by one rule. If only the other side has changed
since, theirs is had. If only this side has, ours is. If both have, or nothing
is known of this very server, the space is named and the owner is asked before
anything is changed. That a space is gone counts only if the server says so when
it is asked for it by name, and not if a list leaves it out or if the server
never heard of it. A space made anew begins empty. (`26b9bc2`, `39d5459`,
`7e665e3`, `7d0b554`, `d43fdd4`, `6b83660` and what is between them)

The mender after that one attacked it before going on, with three servers,
copies put back and runs that were stopped, and found eight more faults in it.
They were mended in the same round (`89a2f6e`, `d0b6f82`, `612dbe3`, `146f69b`,
`9f081da`, `bc9dc0b`, `87476ae`, `6b83660`). Six were left, five of them small
and one written down in docs/identity.md: a server that was put back to an older
copy and written to since is believed, because nothing it can be asked tells
that apart from what its owner deleted.

**68, 69, 75. What the commands say.** Each sentence was held against what was
in both stores. A run that stops says now whether the account is active here, at
the other server or at neither, and what makes it so. (`1485c53`, `fa62c82`,
`e53f950`, `5e8c169`)

**70 to 74. No way on.** Five places where a move stood still or went wrong
quietly: a session that ends while pictures are sent is begun again, a move that
the directory has taken can be finished without the old server, an account that
was made active on both sides can be put right, one that has left is named in
the steps for putting a copy back, and what was written here meanwhile stops the
move before it is lost. (`6fe0c65`, `7ba97ca`, `0253837`, `f583399`, `903c4cd`)

**76. The commit of somebody who came here.** A repo is signed when something is
written in it. Whoever had moved here and written nothing in public since was
served with a commit that the old server had signed, while their DID names this
server's key. Relays could not check it, and no server could take them in from
here. It is signed when the account is made active. A repo is also taken in if
it is signed with a key that its owner's DID had before. (`8c84562`, `ff15625`)

### The second round: files and docs

**47. Pictures, once more.** What a command run as root brings is given to
whoever the store belongs to. (`98d8c22`; the third round found a fault in this,
see 78)

**48.** The sentence says what an app can still do. (`129f74e`)

### The third round: strangers, and what they can learn

**77. Two apps of one person.** The rule of 39 counts whoever is known as one
person, wherever they ask from. So an app that asked too often, or whose address
hung, used up what the person's other apps and their own server ask for. What is
asked is counted by person and network now. That one person has one turn at a
time stays, and docs/spaces.md says what comes of it. (`1314376`)

**79 to 81. Whose registration it is, once more.** The mend for 43 let a member
take over the registration of a stranger, and it was worse than what it mended.
Nobody may have more than four, so whoever had taken over four in one space was
refused the next app, and once one of them lapsed that app was refused to
everybody. It is taken back. A registration counts as whoever's made it for as
long as it is live, and passes on only once it has lapsed and only to somebody
who has room. So 43 is so again, and is accepted: in a space where all 64 places
are taken, an app that a stranger brought can lose its live updates until it
next asks for a member, which is ten minutes at the most. (`351233d`)

**83.** The same mend had a renewal forgotten where only word of a deletion had
failed. (`2947a28`)

### The third round: what others are told

**84. Taken out, and back again.** When a space comes home the list of writers
is put in anew from the copy, and whoever this server had taken out was
forgotten with the old list. Then word that was still owed brought them back.
Those who have an account here are remembered past the copy. Where an app brings
the copy it cannot be told, and docs/spaces.md says that they have to be taken
out once more. (`e32ddff`; see 94)

**85 to 88. How long a host is tried.** Four sentences in docs/spaces.md were
not so, or left out something that somebody with a box at home would want to
know. What the server does is as it was. (`dd8403f`)

**89. What a command brings.** If the server runs while `spaces import` puts
something in, it is told of it. It did not look when to tell others of what had
to wait at first. (`ca52687`)

### The third round: files

**78, 82. A link that root follows.** The mend for 47 gave what a command run as
root makes to the store's owner. Whoever has the server's user could lay a link
to a folder of root's where an account's pictures go, and root then made a file
there that belonged to that user: in the folder of a scheduler that is as good
as being root. No file is made now where such a link leads. docs/store.md says
what is given away and what is not, and that commands are best run as whoever
the server runs as. (`b656334`)

### The third round: moving house

**90 to 93. The record, at its edges.** What was built anew for 61 to 67 held in
the middle and was wrong at four edges: a move out that stopped after a space
had been sent, a space whose members had come and whose repo could not, a space
that was let go of after it had been deleted, and a deletion at a third server.
Each let something that its owner had deleted live again, or somebody read it.
What is known of a space is marked before anything of it is sent. A repo is
fetched and looked through whole before anything of the space is changed. An
empty repo in a space that is not here counts for nothing. And a later revision
at a server that the space was not last the same at is asked about. (`10d60e8`,
`07a7a16`, `662aeaf`, `093563c`)

**94.** docs/spaces.md says when a writer who was taken out has to be taken out
once more. (`6216f6f`)

**95. Let in at the last moment.** The last look before an account becomes
active, which came with the mend for 55 to 58, brought the members up to date
and left what had been deleted meanwhile. Either could be wrong: the newcomer
reads what was deleted before they came, or whoever was taken out in those
minutes is still in. The second was chosen, since nothing new has been written
by then and the owner is told to look. (`d855a8b`)

**96 to 98. Where a move stands.** A run that stops after the directory has
changed says so, says that the account is not active here yet, and what to do. A
space that cannot be looked at once more is said to be here as it was copied. A
code that is refused is told of with how to get another. (`1d56219`)

**99. Public posts.** The oldest fault of this round, from the first `move-out`
in December: it took for granted that an account which had come home was
deactivated at the server it had left. Where that step had failed and an app had
gone on posting there, the next move there put the repo from here in the place
of those posts. It stops now, and says what would be lost. (`1bb1249`)

**100, 102. Whom others are told of.** What somebody else here wrote in a space
that its owner left behind is told to the server that has the space now. And
where an account that is on its way lives is looked up every minute, and not
every ten. (`c3abe8e`, `c6aa967`)

**101, 103 to 105, 107, 108. What the commands say.** A question names now how
many records are here, the day each copy was last changed, and that it is not
known which is the later. Where one side has nothing it says so, and that the
flag deletes what is here. The steps after a copy was put back come to an end.
(`8ec178c`, `ab792d7`, `511b8eb`)

**106. An account that the copy does not have.** If a store is put back to a
copy from before an account came, the keys made for it since are gone, its
identity names this server, and no command here can put that right. The program
and docs/power.md say that now, and to make a copy after every move in. Whoever
named a recovery key when they came can sign the way out with it by another
tool. (`627eed6`)

**109.** A sentence in docs/store.md was of last month. (`6216f6f`)

### The fourth round

Nobody found a fault here that a stranger could use, or one that the third round
had made worse than it was before. What was found is at the edges of moving, in
what the commands say, and in the documents.

**110. Two against a third.** The counting of 77 lets somebody ask at each
network they come from. Two people who are known and ask from three networks
each can hold the two turns that are kept from strangers, while strangers from a
dozen networks hold the rest. The mend that was proposed was built and tried. It
let one app whose address hangs shut out the other apps of its own person with
no second person to help, so it was not taken, and docs/spaces.md says what two
can do. (`9823031`)

**111. Links that root made.** The mend for 78 refuses a link to a folder that
is not the store owner's, whoever made it. To let root's own links pass was
tried, and root was led away once more, by way of a folder of the server's user.
The refusal stays, and says to run the command as whoever has the store.
(`2f9eade`)

**112, 113, 116. Taken out elsewhere.** That somebody was taken out of a space
is known only at the server where it was done. In three more cases they are back
on the list after a move though they have written nothing since. The rule of the
space would let them write in any case, and once they are taken out again they
stay out. The program is as it was, and docs/spaces.md has all four cases in one
place. (`9df7ea5`, `2d83180`; see 94)

**114, 115. Members without the records.** The members of a space and its
records go to another server in two requests. If the second is refused each
time, and the space is then left with `--leave-space` or `--without-spaces`, the
members there are the new ones and the records the old. Sending the records
first would only turn that round. It is said now where the run stops, and again
when the space is left. The same can happen here where the disk has room for the
records once and not twice, and is said too. What a move had marked as still to
come is forgotten once the account is active, so nothing is replaced for it
later without a question. (`f15ed23`, `7a2c6b2`, `097bc9d`)

**117 to 119. After a copy was put back.** The question which of two copies of a
space is to stay gives a day only where it is that of a change. An account that
was away when the copy was made is told the command that makes it active again.
And `solarpds wake` is printed with its store everywhere. (`587e788`, `c4d3c4f`,
`fc4fd12`, `b9228d8`)

**120 to 123. The documents.** docs/power.md says how a copy of the store is
made, and its steps were run as they are written with a server beside them. The
other three were sentences that had been true once, or were hard to follow.
(`a4f11d7`, `1d92d04`, `0ba26be`, `b6d265b`, `e4e90b4`)

### The fifth round

Two read what the fourth round had changed, one of them as somebody who has to
follow docs/power.md with the only copy of an account. All that was found has to
do with a copy that is put back, or with a move that stopped half way. About
half had come in with the fourth round's mends or was a case that they had
missed.

**124, 126. Active nowhere.** The first run of `move-in` prints the command that
finishes a move, for whoever was away when the copy was made. It asked for more
than that command needs, and it asked too late: it signed in at the other server
before it looked at anything else. (`7f04d72`)

**125, 128. Which is the later.** The question says now of such a space that
only the policy and the members may be from that day. What `spaces renew`
prints, and docs/power.md, tell apart who moved away since the copy and is still
there, who did and came home, and who was away when it was made. (`af616d3`,
`fc32b9e`)

**127. Said once.** To say it again the store would have to keep that it had
begun to send a space there, and a later run would then have taken what is there
for something it knows. docs/identity.md says when it is said. (`fc32b9e`,
`22fcde0`)

**129. Root's file.** A file for the lock that root makes is given to whoever
has the store, as folders of pictures are. (`0219827`)

### From the sixth round to the last

What the fifth round changed in `move-in` was small, about 100 lines, and one
reader looked at nothing else. It had brought in 130 and 131, and 132 was there
before. What was changed for those was read again, by one, and then by two.

**130 to 132. Whose move.** The run that was meant to help whoever is active
nowhere looked for an account that this may be, and took the only one it found.
It names it now, and says what is lost if a move is finished while a server is
only asleep. (`95ab5a5`)

**133 to 138. Whose word.** Mending that line by line had brought in something
new three times over, so it was made simpler. Without the old server's word a
run acts only for an account that was named, by its DID or by a name that no
other account here goes by, and lists the others. What it prints has the DID in
it and none of the identity's keys, and a session for another DID ends the run.
For that the second run had to know a finished move by the server's address and
the store's key alone, which puts 137 right as well. (`150f30d`)

**139 to 146. Not by a name at all.** The simpler rule still had a name be
enough where nobody else went by it, and two readers found four ways round that.
So now a name is never enough. Without the old server's word a run says which
accounts may be meant, with what the directory and the store call them, and does
nothing until one is given by its DID. That is one run more for whoever is in
that place. The move is made by then for the directory, whatever rotation keys
are in it, so a run that finishes one names the keys that nobody gave (139). An
account that left here and came home is told if the directory's log has another
server for the last one than was given (141, 144). `activate` is printed only
where there is nothing to finish a move with, and says itself which spaces are
not here (142, 145). (`15ae9e4`)

One of these readers wrote a test in which people do what is printed, and
nothing else, in every order that the words allow: six ways to have become
active nowhere, five kinds of server, five names to sign in by, three wrong
addresses and a wrong password. It stays in the tree (`review38_people.rs`), and
is what any further change of these words is held against.

**147 to 153. Two addresses, and who lives here.** The rule about names held:
two more readers found nobody who is acted on by a name alone. But what is said
to those who came home from a server with two addresses had lost its end, and
the flag that 146 had made to be heeded was heeded for too many. It is only for
an account that is on its way now, which the document that is kept here tells,
so that document and the activation are one step in the store. The random
histories had found that they were not. The keys of 139 are named before
`activate` is, too, and a run that finishes a move names the last server by the
log where there were several (153). It does not stop for that, since the log of
nearly everybody who has been at Bluesky's own servers for some time has two
addresses. (`73cbde0`)

**154 to 157. One flag less.** Two readers more found six things, which are four
here and all low. Most came from `--replace-space` being heeded in some runs
that finish a move and not in others. The rule is the older and simpler one
again: such a run replaces nothing here. What was added is that it is said
beforehand, with the two moves that bring the other copy (155, and once more 146
and 148). The command for another address says which flags it does not have
(154), an account that may live here is said to be one (156), and the last
server by the log is named also where the first of two lets nobody in (157). The
random histories take either of the two commands that are printed now. They had
only taken the second, and so had hidden 154. (`fdc8749`, whose message counts
eight findings; there were six.)

**158 to 160. Good advice.** With the mends of the round before, the author had
the program say in place of the flag what brings the other server's copy, and it
was one sentence too much. The two moves do bring the space, and the first of
them costs what was posted in public at the other server meanwhile (158, which
is 128 again, with the program itself sending people there). The run says now
only what becomes of the space. The way is in docs/identity.md, with what it
costs and what to look at first. (`8b3b978`)

The random histories had followed one of the two printed commands to a server
that no name server knows, and failed for it. With that put right, 1,600 of them
gave eight that ended otherwise than somebody who knows it all would have had
it. In four, what was replaced or taken away had been given up on purpose at
another server. One was known (below). In two, a deletion had brought a space
back to just what it had been once, and was not seen as a change. No document
had that. The author had put down the eighth to a limit that was known as well,
and the last reader showed that it was not (162).

**161 and 162. A repo that is not there.** An emptied repo stays where it was,
here and at the reference. So a space that is there without one, where there had
been something in it, was deleted and made anew, or that server was put back to
a copy. Both were taken for the first, and are asked about now. It is as old as
the rule for moving itself, and the one change of the rule since the fourth
round: by reading, it can only have more asked. (`f91b9e4`) Of 900 more
histories with it, 300 of them the same as before, three ended otherwise, all of
them in one of the ways above.

There the readings ended, not because a reader had found nothing, but because
what was found was small and took three or four unlikely things at once.

## What is known and left as it is

Each of these was found, weighed and left. Mending it would have cost more than
it does harm, or is not this program's to do.

- **A place that a stranger's app has.** Where all 64 places of those who are
  told of a space are taken, an app that a stranger brought can lose its live
  updates until it next asks for a member (43).
- **One line for many people.** Behind a proxy that does not send
  X-Forwarded-For everybody comes from one network, and shares what one may ask
  for. docs/server.md says how the proxy is to be set.
- **A server that says what is not so.** A server put back to a copy, and
  written to since, is believed when it is asked what it has. Policies and
  members have no revision to tell by, so whoever was let in there after that
  copy is dropped here with the next move in, and nothing is asked. One of 640
  random histories came to that, one of the 1,400 of the ninth round, one of the
  1,600 after the eleventh, and one of 400 that the last reader ran.
- **Taken out, and an account made active again.** If a copy brings a space that
  has no members and no writers in it, whoever has an account here and was taken
  out at the old server is a writer again once the owner's account is
  deactivated here and made active again. No test holds this.
- **Two steps that a kill can come between.** When a space comes here, what is
  known of it is written down in two steps, some microseconds apart.
- **An account that is half here.** No command drops an account whose move in
  was given up. It stays in the store, active nowhere, and in nobody's way.
- **A space that is half moved.** Its members and its records go one after the
  other, so a run that stops in between and is not run again leaves new members
  with old records. It is said, and not prevented (114, 115, 127).
- **A deletion that brings a space back to what it was.** Whether something was
  changed is told by what is there, so this is not seen as a change, and the
  store does not keep that there was one. Two of the 1,600 random histories
  after the eleventh round came to it: in one a deleted record stayed at the
  server that the account moved to, and in the other one came back. So did one
  of the last 900. Each took an unfinished move, or a space left behind with
  `--leave-space`, and a way over a third server or a copy put back.
- **Two people who are known, and a crowd.** They can keep others from being let
  in with a new app for as long as they go on (110).
- **Taken out at another server.** After some moves somebody has to be taken out
  once more (94, 112, 113, 116).
- **A second run by name that asks once more.** If a second run was cut off and
  the directory has another address for the old server than the one that was
  given, an account that has been here before is asked about, and the command
  that is printed goes on (147, 151).
- **Posts from the time away.** Whoever puts a store back to a copy from before
  they were away, and then moves out to the same server again, replaces what
  they posted there meanwhile without a word. Public repos are not compared
  (128).

## What held

- **A stranger gets in nowhere.** 8,880 pairs of requests (37 names of methods,
  five verbs, eight kinds of stranger), 60,000 damaged requests over real
  connections, 10,800 in which the stranger's own servers answered nonsense and
  60,000 rounds at the parsers alone: no panic, no answer that told whether a
  space is there, and no way in. The random ones were run again in the third
  round with other seeds.
- **Signatures beside the reference's own packages.** Some 34,000 rounds made at
  random, each with a signed request, a wish for a signed answer and a token.
  This server never took what the reference refuses. 4,000 key agreements and
  1,700 set hashes came out the same.
- **Every method beside the reference.** 284 forms of request with a person's
  own session, 118 reads with a credential, about 85 archives made by hand and
  102 writes. What differs is stricter here, or is listed in
  tests/oracles/spaces/kept.mjs.
- **Scopes.** 1.68 million questions about 140,000 lists of scopes: never more
  given than the reference gives. Each right had its line on the page. An app
  password and `transition:generic` give nothing in a space.
- **Nothing of a space is public.** `getBlob`, `listBlobs`, `listRecords`,
  `getRepo` and the like do not show a private record or picture, before, during
  or after a public record names the same picture.
- **Taking back.** A member who is put out is given no new credential. No server
  went by a credential after it had taken word that it is taken back, also after
  a restart. A token that is to be used once was used once, also when it was
  shown three times at the same moment.
- **The store.** Programs killed at random moments, with one and with two on the
  same file (80 rounds and 5,729 steps with two), power cut by dropping every
  write that was not synced yet (over 7,000 steps, and 153 rounds of a whole
  server under three apps), and a disk that fails or is full: nothing that had
  been acknowledged was lost, and `spaces check` found nothing wrong.
- **Old stores.** Programs of 51f6265, 5e56bf4 and a5f2ab8 took turns with this
  one on the same file. A store of version 11, from before spaces, was opened by
  the new program and killed 120 times while it was: each time the old version
  was whole, or the new one.
- **A small world.** 524 random histories in a row with three servers whose
  clocks were wrong now and then, eight people and four or five spaces, with
  restarts, naps, cuts and moves. In the end every reader had just what the
  writers' own stores have, nobody else was let in, and nothing was owed. The
  simulation was tried on servers that had been broken on purpose, and found
  most of them.
- **At rest.** A server that is owed nothing has no thread that wakes. With word
  owed to a host that is down it slept through the minutes between two tries.
- **Moving.** Every request of `move-out`, and of both runs of `move-in`, was
  cut in six ways, some against the reference PDS and its directory as well:
  never active at both servers but between the last two steps, which is said,
  and the same command goes on. In 24,108 histories between two servers, with no
  flag and no cut, nothing was lost and nothing untrue was said (a model of the
  rules).
- **What was there before.** A public write, a login and a public read cost
  about what they did before there were spaces. `listRecords` takes 10 per cent
  more instructions, which comes from building for size.
- **Between two mends.** After the second round five readers looked only for
  what one mend had done to another. Random histories between this server and
  the reference (16 of 60 and 80 steps, played both ways) and the whole
  comparison came out clean.
- **Between two mends, once more.** In the fourth round 1.9 million histories of
  up to five steps, moves and deletions and copies put back among them, went
  through a model of the rule that decides what comes along, which was told the
  truth by the history and not by the store. The rule never dropped or replaced
  anything without a question, or a word about it. An account with spaces was
  moved five times between this program and two reference PDSs, with nothing
  asked and with the right records, writers and members at each end.
- **Whose registration it is.** 60 random histories of 1,200 steps lost none and
  counted none twice. The random history of the third round could not have told,
  since it asked the store for the truth. The new one fails with the two faults
  that were put in on purpose.
- **Who writes.** 240 random histories of a space that moves, held against a few
  lines that stand for one host all the time. Nobody who ought to be a writer
  was kept out, but for one case that is written down (their first write between
  the last copy and the end of a move counts with the next one).
- **Whoever does as they are told.** In 4,618 runs people whose account is
  active nowhere did what `move-in` prints. Each ended with the account active
  here and nowhere else, with all that could be had, or was told beforehand what
  would be missing, and nobody else's account changed.
- **Random moves, once more.** 1,400 histories in the ninth round, on two states
  of the program. Two of the first 700 showed that a kill could come between two
  steps that had to be one. Of the other 700 two come out as wrong, and were
  judged by hand not to be: in one it had been said at another server that the
  space is to be replaced, and in the other the test takes the half of an
  earlier run for something that was there. After the eleventh round it was
  eight of 1,600, one of them a fault (162), and three of 900 with the program
  as it is now. The test was left as strict as it is, so it fails for those that
  are known too.
- **Waking.** 200 public writes with nothing new for a space never came to more
  than two looks at the store, whatever the other host answered and wherever the
  clock stood.
- **The documents.** Every command in docs/spaces.md, docs/power.md,
  docs/identity.md and docs/trying-it.md that needs no internet was run and did
  what is said there. Every number in the table of bounds is the code's.

- **All of it at the end.** At f91b9e4, on x86-64, 2,646 tests passed and none
  failed. Fifteen are left out of such a run. Seven of those that take minutes
  or have to be alone, or want an older program, were run by themselves and
  passed, three are the measurements in docs/spaces.md, one more prints figures,
  one is run by another test, and three ask the internet and were not run. All
  nine comparisons with the reference (`tools/compare-*.sh`) passed. How far the
  tests ran as ARM is in docs/targets.md.

## What was not tried

- Any real app, account, host or directory, or anything over the internet. The
  other servers were the reference PDS on the same machine, this program, or
  stand-ins.
- Any implementation of spaces but Bluesky's own. Where the proposal and the
  reference part, the reference was followed, and both may still change.
- A board, an SD card, a real power cut. Power was cut by dropping writes, and
  disks were filled by a limit on the size of files.
- Moving to or from a server that is neither this program nor the reference.
  Moving between two of this program needs the other end to do what it does not
  do yet (docs/identity.md), so stand-ins on its store played it.
- Moves that were begun with an older version of the program and finished with
  this one.
- An account with very many spaces, very large repos or many pictures on a slow
  card.
- IPv6, which the machine used does not have. Strangers from many networks were
  played by a header that a proxy sets.
- Whether the time an answer takes tells anything. The machine was shared, so
  the number of look-ups and of steps was compared and not the time.
- Firefox, Safari, a phone, a screen reader. The page was looked at in Chromium
  at the width of a phone.
- The RFCs line by line. HPKE is held by its own published vector and by
  agreeing with the reference on the wire, request signatures by the latter
  alone.
- A move while the clocks of the two servers differ, or while one of them jumps.
- File systems without owners or modes, and systems other than Linux.

# Review of the pages, the power figures and the battery helper, made on b891ea7

The server got pages for the people whose accounts it keeps, two more for the owner of
the box, a record of what the battery and the sun did, and a helper that asks a power
station over Bluetooth. This is what was found wrong with them before they went in.

- **The pages.** The front door, the account, its apps and its app passwords; and for
  the one account that `solarpds owner` names, Power and The box. No script, no cookie,
  no request to anywhere else.
- **The figures.** `solarpds power --battery --sun --draw`, summed by the hour and the
  day in the store.
- **The helper.** `tools/battery`, a separate program in Python that nobody needs who
  has no such station.

Every reviewer was an AI agent, as the authors were. No person has read this code yet.
The design was attacked by three before anything was built, and four built it side by
side. Then four read the joined tree, each with a worktree of their own: one as somebody
who wants something that is not theirs, one as the person at the page, one with a model
of the figures written from the design's words and not from the code, and one who
followed docs/battery.md word for word on a fresh Ubuntu with a stand-in for the
station. Two judged and mended what they reported, and one more doubted the mends.

## What held

- Forms sent from another site, tickets of another account, tickets after a new
  password or a change of the owner: refused at all five places. A frame of the front
  door was blocked by Chromium. 6,000 random forms brought no answer of the 500s.
- An account that is not the owner's learns no figure, no path, no time zone and no
  other account's name. Without signing in nobody learns the battery.
- 1,500 random histories of readings, 147,813 in all, against the model: no difference
  in the tables or in any sentence. 60 more with the store copied and put back.
- 18,466 requests to the program of b891ea7 and to this one with the same store,
  awake, asleep, locked and damaged: the same status, headers and bodies wherever the
  pages were not meant to change them. That was asked because the errors inside were
  rebuilt to save bytes.
- An idle server still does not wake. 40 rounds of winding down and waking with
  readings all the while: every wind-down could say that the power can go.
- Nothing sticks out of a page and nothing is too small to press at 1280, 820, 390 and
  320 wide, nor at 320 with letters at 200%. Every place can be reached by keyboard.
- 64,000 sets of made-up figures from a hostile station gave only lines of plain
  numbers to the server.
- The helper found its station again after Bluetooth was stopped, the station switched
  off, the server killed or updated, and the clock moved by a day, a month and a year.

## What was found

R1 is the one who wants something, R2 the person, R3 the figures, R4 the helper.

| # | severity | finding | |
| --- | --- | --- | --- |
| R2-1 | high | "Every app is signed out", though one that came in by an app password goes on. Somebody who lost a phone reads that and stops there | mended |
| R2-2 | medium | pressing twice on a slow line makes an app password, loses it, and says that none was made | mended |
| R2-3 | medium | the time until the battery is empty goes by the last night even on a grey day, when it falls several times faster | mended |
| R2-4 | medium | going back in the browser ends at the browser's own error, and two of our pages told people to go back | words; Back itself still can |
| R2-5 | medium | the server's name at the top led out of what one was signed in to | mended |
| R2-6 | medium | at night the line of the draw cannot be seen where it crosses the bars | mended |
| R2-7 | medium | a draw under half a watt is said to be 0 W | mended |
| R3-1 | medium | two ceilings on memory are passed, by the larger schema | mended |
| R4-1 | medium | while Bluetooth hangs, the helper hands over its last figures as fresh ones | mended |
| R4-2 | medium | what a script for other batteries complains of is thrown away | mended |
| R1-1 | low | a tab of the owner's left open on any place opens Power and The box for seven days, and the document said otherwise | words |
| R1-2 | low | the state that anybody can read, and since when it holds, tell about when the battery passes the owner's marks | words |
| R1-3 | low | an app that asks for an app password is sent to the machine, though there is a page now | mended |
| R1-4 | low | the helper's packages had the network while `scan` and `look` ran them | mended |
| R1-5 | low | `solarpds power` into a pipe that closes early sometimes ended in a panic | mended |
| R2-8 | low | memory was given in a unit that made 8 GB into 8453 MB | mended |
| R2-9 | low | full stops at the end of some lines and not of others | mended |
| R2-10 | low | thrifty is said and nowhere explained | mended |
| R2-11 | low | the night that the estimate goes by has no day | mended |
| R2-12 | low | a reading from days ahead is given by its time of day only | mended |
| R2-13 | low | the hour that has just begun counts as one without a reading | mended |
| R2-14 | low | sun in and drawn do not add up, and nothing says why | mended |
| R2-15 | low | "139 Wh in 19 h" reads as 19 hours of sun | mended |
| R2-16 | low | ten years of days are kept, and only seven can be seen | words |
| R2-17 | low | three rows at the top of a phone | mended |
| R2-18 | low | two sessions of one app on one day cannot be told apart | mended |
| R2-19 | low | a friend who is refused reads the command that would replace the owner | mended |
| R2-20 | low | two documents are named without saying where they are | mended |
| R2-21 | low | `/account/` and `/Account` are not found | left: that page leads on |
| R3-2 | low | after a clock that was ahead, "Today" was not the same on two pages | mended |
| R3-3 | low | a clock that is ahead does take true hours away, against what the comment said | words |
| R3-4 | low | a reading with no server running writes 100 KB and not 40 to 70 | words |
| R3-5 | low | on a full disk the state cannot be set to thrifty | left, and written down |
| R4-3 | low | a script for other batteries that hangs once is never run again | mended |
| R4-4 | low | now and then the reason of a refused reading was cut off | mended |
| R4-5 | low | three states that wrote to the log for as long as they lasted | mended |
| R4-6 | low | what comes from the wall was counted as sun for a panel on a USB-C port | mended |
| R4-7 | low | after a start, readings were kept by a clock that was not set yet | mended |
| R4-8 | low | the helper kept the time zone that it started with | mended |
| R4-9 | low | which other models can answer was said wrongly for three of them | mended |
| R4-10 | low | the steps did not fit together in another order | mended |
| R4-11 | low | three small gaps in the guide | mended |

The one who read the mends found four things more. The mend of R2-3 had the page go by
the fall of a few hours ago while the battery was filling up again. The guide sent
people the wrong way for one message in the log, and did not say how the time until
empty is reckoned. And a comparison with the reference PDS had not followed an earlier
mend of the sign-in. All four are put right.

R3-1 was closed by a setting: SQLite sets 48,000 bytes aside for itself with each
connection, and now 36,000, with which it did the same work to within one per cent where
the reviewer measured it. A read went from 216,872 bytes at its highest to 204,808. The
ceiling stays at 215,000.

## How it stood at the end

Of the tests of the server, 3,278 passed in the last whole run, one failed and 23 are
left out unless they are asked for. The one that failed waited a little too short a time
for a second to be over. It was so before, and it waits longer now. Another that could
fail by the letters of a random name, once in some hundreds of runs, was put right too.
The helper has 42 tests of its own.

The program for 64-bit ARM is 3,377,480 bytes, 20,224 more than at b891ea7, and above
its ceiling, which b891ea7 had passed already. All other budgets hold. That is less than
the pages weigh. They and what the store keeps for them are some 55 KB, and some 35 KB
were won back in code that was there before, by keeping large errors behind a pointer.

The helper takes 50 MB on the disk and some 42 MB of memory, beside a server that takes
about 6. The time between a small script and the same figures is the owner's to weigh:
docs/battery.md has both ways.

## What nobody has tried

- A Raspberry Pi, a real power station, a real panel or a real Bluetooth radio. Whether
  an Anker SOLIX C300 lets this helper in is not known. The library that it uses was
  written against recordings of a C300X.
- A phone, any browser but Chromium, a screen reader, or a password manager.
- What the readings cost an SD card over years.
- The line on The box about a supply that is too weak, which was only read.
- Whether looking for a station that is switched off disturbs the Wi-Fi of a Pi, which
  shares its radio.

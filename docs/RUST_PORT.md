# LLM-Selfbot in Rust

What each part of the Python app becomes, in which order, what it costs today and what the Rust one has to beat. Kept up
to date as the work goes: a part's state changes here in the same commit that changes the part.

States: *not started*, *being written*, *same answers* (it passes the same tests as the Python one, which still runs),
*done* (the Python one is gone).

## What the app costs today

Release v1.8.1 on GitHub's Windows machine (`windows-latest`, 4 cores), by `scripts/measure.py` (workflow "Measure").
Three accounts, a stand-in for the AI that takes 0.3 s, twelve messages, each build measured twice. CPU is percent of
**one** core. Memory is what only the app uses, everything it started included.

| | Installed | Portable | Installed, window open | Portable, window open |
| --- | --- | --- | --- | --- |
| Download | 62.4 MB (163 MB once installed) | 55.6 MB | | |
| Panel answers after | 1.5 to 2.0 s | 6.7 to 14.3 s | 2.0 to 2.2 s | 7.7 to 8.7 s |
| Three accounts up after | 3.0 to 3.7 s | 8.4 to 15.8 s | 4.5 to 4.7 s | 9.7 to 9.8 s |
| Memory, idle | 265 MB | 267 MB | 548 MB | 548 MB |
| Memory, busy | 319 MB | 321 MB | 606 to 638 MB | 609 to 642 MB |
| CPU, idle | 0.55 to 0.62% | 0.55 to 0.70% | 5.0 to 18.6% | 3.8 to 6.2% |
| CPU for one message | 0.14 s | 0.14 s | 0.28 to 0.29 s | 0.19 to 0.25 s |
| A page's request, usually / at worst | 3 ms / 356 ms | 4 ms / 380 ms | 12 ms / 322 ms | 2 to 11 ms / 605 ms |
| Processes | 4 | 5 | 11 | 12 |

Where it goes: a whole Python, about 65 MB, for the panel and again for each account, and the window (WebView2) with 280 MB
and most of the idle CPU. The portable one also unpacks itself at every start. That machine has no graphics card, so the window costs more CPU there
than on a real PC.

**Not measured:** accounts that open Chrome (they need real accounts), so their Chrome's own memory is not in the table,
and real voice calls.

### What the Rust app has to reach

Every number above, and these:

| | Goal |
| --- | --- |
| Download | one .exe under 50 MB with calls in it, its installer under 25 MB |
| Panel answers after | under 0.3 s |
| Memory, idle, three accounts | under 40 MB, plus the window only while it is open |
| CPU, idle | 0.0% with the window closed |
| CPU for one message | under 0.02 s |

A goal that turns out wrong is changed here with the reason, not quietly.

And it has to stay a pleasure to look at. The Svelte interface comes along whole, with every animation and transition it
has today:

- Frame times are measured in the same places before and after a change. An animation may not drop below the screen's own
  rate while the bot works.
- What moves is `transform` and `opacity`, which the graphics card does by itself. Anything that makes the page lay
  itself out again while it moves gets rewritten.
- Nothing is drawn while the window is hidden, and what the interface shows arrives by event, not by asking over and over.

And it has to be yours to change, everywhere it makes sense:

- **Voices:** pitch, speed and effects for each one, mixes of two, and voices brought from a file. In Call Bot today.
- **Personalities, words and setups:** your own, saved to one file and opened from one. In Call Bot today.
- **Providers:** any that speaks the OpenAI way, added in the panel. In the Python app today.
- What gets shared never holds a key, a token, a device, a person or a chat. A file from someone else can only add to
  those lists: it can't turn anything on, and a voice from outside is tried in a separate process first.

### Call Bot

Built and tested by the workflow "Call Bot": the unit tests, and real calls between two virtual speakers with stand-ins
for Discord and OpenCode. Measured there, on a 4 core machine without a graphics card. Processor is a share of the whole
machine:

| | Processor | Memory |
| --- | --- | --- |
| Turned off | 0.00% | 22 MB |
| Window open, turned off | 0.02% | 66 MB |
| On, quiet call | 0.08% | 929 MB |
| On, people talk without a break | 9 to 12% | 1082 MB |
| It answers three times in a row | 23 to 26% | 1152 MB |
| On, nobody said anything for 5 minutes | 0.05% | 42 MB |

The first version kept its gigabyte the whole time. On the owner's PC it took 2 to 3% in a call, and that has to be
measured again there.

`Call Bot.exe` is 31.1 MB (13.0 MB to download), and most of it is the speech library. `opt-level = 3` or `"s"`, by the
numbers: `"s"` saves 2.0 MB, but a look at a 1440p stream then takes 96 ms of processor instead of 65. So it stays at 3,
with full LTO, one codegen unit and no symbols.

### Call Bot inside LLM-Selfbot

`callbot.exe --bridge` is Call Bot without its window. LLM-Selfbot starts it when the Calls page opens or an account that
picks up through it rings, and closes it 90 seconds after nobody needs it. They talk in lines of JSON, on its input and
output:

| Part | Where |
| --- | --- |
| Call Bot's side | `callbot/src/bridge.rs` |
| LLM-Selfbot's side: its models, persona and memory answer, its call settings decide on a ring | `app/voice/discordapp.py` |
| The page's connection, and files in and out | `app/web/routes/callapp_routes.py` |
| The page | `webui/src/pages/Calls.svelte`, `webui/src/lib/calls/` |
| Which accounts pick up through it | `bot.calls.through_app` in config.yaml |

The Windows build makes it first and packs it. Tests: `tests/test_callapp.py` with a stand-in for it anywhere,
`tests/test_callapp_real.py` with the real one in the Windows build, and a whole call on virtual speakers in
`callbot/examples/bridge.rs`.

### The Rust half in front of the Python app

The first piece (`rust/`): the page itself, the app's preferences, keys and `.env`, the settings, everyone's and each
persona's, what the dashboard and the account cards count, the log, the accounts' processes, the Models page, the personas,
the pictures, the chats, the System page, and the Ask box with its tools. What it doesn't have yet goes on to Python behind it. Linux, 300 questions each, the same made-up data folder:

| | Python | Rust |
| --- | --- | --- |
| The page | 0.99 ms | 0.08 ms |
| Its main code | 12.6 ms, 124 KB | 0.09 ms, 106 KB |
| The settings | 1.3 ms | 0.2 ms |
| Every setting described (the Settings page) | 10.3 ms | 1.9 ms |
| Saving a setting | 15.1 ms | 1.9 ms |
| The dashboard's numbers, 1,160 replies | 1.7 ms | 0.8 ms |
| Behind one of them, 90 days | 4.3 ms | 2.3 ms |
| Every account's week | 2.6 ms | 1.6 ms |
| The Accounts page, five accounts running | 0.8 ms | 0.3 ms |
| The log's last 500 lines | 0.6 ms | 0.2 ms |
| The Models page, 32 providers | 7.9 ms | 0.6 ms |
| What each model was used for | 1.4 ms | 0.6 ms |
| Looking which local servers run | 4.3 ms | 0.8 ms |
| The state of the local server in use, 12 models | 2.4 ms | 1.3 ms |
| What is stopping the bot (Health), looked at afresh | 1.2 ms | 0.4 ms |
| The Personas page, three of them | 3.1 ms | 0.9 ms |
| The Ask box finding a setting | 5.4 ms | 2.5 ms |
| The Ask box changing one | 19 ms | 4.1 ms |
| A reply, on top of the model's own time | 6.5 ms, 7.6 ms of processor | 0.6 ms, 1.1 ms of processor |
| The first one after starting | 460 ms | 3 ms |
| Memory for writing replies alone | 82 MB | 8 MB |
| Saying a line, on top of the provider's own time | 6.7 ms | 0.7 ms |
| A call's whole turn (hearing, thinking, saying), on top of theirs | 27 ms | 2.8 ms |
| This computer's voice: a line of 3.3 s | 0.47 s | 0.46 s |
| The same, after it was let go of: memory still held | 278 MB | 0 MB |
| The Pictures page, 24 photos of 12 megapixels and a video, the first time | 494 ms, at every start | 381 ms, once |
| The same after that | 2.6 ms | 0.8 ms |
| Their small copies: made, then shown again | 1.14 s, 4.2 s of processor, then 39 ms | 0.49 s, 1.0 s of processor, then 7 ms |
| A megabyte from the middle of a video | 3.3 ms | 0.5 ms |
| Memory while it does all that, at most | 888 MB | 36 MB |
| A photo of 12 megapixels with one filter on it, small, to look at: the first | 37 ms | 40 ms |
| The same with all 24 on it | 102 ms, 148 ms of processor | 38 ms, 68 ms of processor |
| Putting a filter on eight such photos | 2.7 s | 1.9 s |
| Memory while it does that, at most | 380 MB | 134 MB |
| Adding an iPhone photo (HEIC) of 12 megapixels | 676 ms (15.4 s before this was looked at) | 362 ms |
| A JPEG of 12 megapixels, kept as it is | 49 ms | 4 ms |
| A JPEG of 48 megapixels, made smaller | 0.80 s | 0.66 s |
| A PNG of 9.7 MB that has to become a JPEG | 4.3 s | 2.2 s |
| A screenshot, PNG and BMP | 45 and 377 ms | 15 and 188 ms |
| Memory while it adds those, at most, and once it is done | 657 MB, 199 MB | 356 MB, 55 MB |
| The Memory page, 3,000 people and 18,000 things known of them | 296 ms | 75 ms |
| One of them, writing something down about one | 1.5 and 2.3 ms | 0.6 and 0.5 ms |
| The Chats page, 75,000 messages kept: who it talked with | 13.1 ms | 9.4 ms |
| An old chat of an account that is stopped, opened | up to 25 s of waiting for the account, 60 s for one in a browser | 0.8 ms |
| Searching one chat | 5.4 ms | 1.9 ms |
| Searching all of them, a common word and a rare one | 241 and 301 ms | 39 and 84 ms |
| The System page: what is missing (the doctor) | 1.9 ms | 0.5 ms |
| Its address and QR code | 2.4 ms | 0.3 ms |
| How much is kept, 6,000 files and 100 MB of them | 153 ms | 11 ms |
| Packing all that into a backup | 1.81 s | 0.75 s |
| Putting one of 23 MB back | 139 to 170 ms | 91 ms |
| Memory while it does those, at most | 104 MB | 39 MB |
| Reading someone's own Telegram export, 200,000 messages | 1.22 s | 0.35 s |
| Discord's, 1,500 channels and 90,000 messages | 0.61 s | 0.11 s |
| Counting, picking and writing a persona from 280,000 messages, the model's own time left out | 2.36 s | 0.25 s |
| Memory while it does those, at most, and once it is done | 763 MB, 674 MB | 160 MB, 22 MB |
| Reading a web page of 1.5 MB, the site's own time left out | 319 ms | 20 ms |
| Looking something up, the model's and the sites' own time left out | 30 ms | 4.6 ms |
| Something Python still answers | 0.38 ms | 0.44 ms, the way through included |
| Memory | 66 to 82 MB | 5 to 14 MB |
| Looking after five accounts, nothing going on | 0.17% of one core, 33 wake-ups a second | 0.00%, next to none |

It is one file of 25 MB, of which 2.7 are for talking to providers over HTTPS and 5.4 for reading phone photos, zips and rarer pictures. That part starts with the first question it
is needed for, and takes 4.5 MB of memory from then on. With this computer's voice in it (`--features voice`) it is about 55 MB:
that costs 1 ms more to start and no memory of its own until it speaks or hears, in a program apart that takes about 270 MB
and is gone five minutes after the last word. Two threads each: four took twice the processor and were no quicker.

It costs nothing while nobody asks. Until the accounts move too it comes on top of the Python app, so it is off unless
`LLMSELFBOT_RUST` is set: `1` for the one cargo built, or a path. `app/web/front.py` starts it and is told what it wrote.

The two talk in lines of JSON, on the Rust half's input and output (`rust/src/link.rs`): what goes in the log, what
happened in a chat, and what Python wants done with an account. `app/web/remote.py` gives the rest of the Python app the
same supervisor as before, whoever has the accounts. If the app is killed, the Rust half has them log out before it ends
too. If the Rust half is, it is started again and the accounts with it, but for the ones stopped on purpose.
`tests/test_workers.py` tells one story to both, with pretend accounts that crash, won't stop and get their login
refused, and expects the same answers.

### Accounts inside the Rust half

A Snapchat, X, Reddit, WhatsApp, iMessage or Telegram account is no program of its own any more there, but a task
(`rust/src/bridge/`): what comes in, who gets an answer and when, the commands of the panel and of the control bot, nudges, moods and
what the pages hear. The ones that have Snapchat's or X's page open are still the Node runners, started by it and talked to the same
way as before; Reddit's is Rust too (below). Linux, one account, a pretended runner, the model's own time left out:

| | Python | Rust |
| --- | --- | --- |
| Memory, nothing going on | 35 MB | 7 MB, the whole program |
| Memory after 20 messages | 74 MB | 12 MB |
| Each further account in the app, nothing going on | another 35 MB | under 1 MB |
| Processor, nothing going on | 0.03% of one core | 0.00% |
| Processor for one message, with what is remembered of it | 22 ms | 9 ms |

That is the same for Snapchat, X and Reddit, and without the browser the page is open in, which is
the biggest part of it, and the Node runner that drives it.

On X and Reddit there is more than chats (`src/feeds.rs`, `src/bridge/feeds.rs`): the posts of people it writes with are looked at before
it answers them, and what is said under a post is answered under it. The code X or Reddit emails at a sign-in is read from the owner's
own mailbox (`src/mail.rs`, a small IMAP reader that opens it to read only). The mailboxes in Settings are `src/mailboxes.rs`: one is
only kept once it opened, and the contract group `mail` does it with a made-up mail server over TLS. Not tried: a real X or Reddit account, or a real mailbox.
Making posts of its own (`x.posting`, `reddit.posting`) has never worked, in the Python app either: the settings are there, but nothing
ever asks a runner to post. It is left as it is until the owner says what it should do.

TikTok and Instagram accounts are answered for in the same way. What is up there is watched rather than
read (`src/clips/`): a TikTok, a post, a reel, a story or a Spotlight, whoever sends a link to it and on whichever platform. Around that
(`src/clips/known.rs`, `src/bridge/feeds.rs`): who somebody is there and what they put up since, a comment under a post and an answer to
one, a word about a story, a Note, and a TikTok or a reel for whoever asks for one. On a TikTok LIVE of its own it answers in the chat
and out loud, and it can drop in on somebody else's (`src/live.rs` for the rules, `src/bridge/live.rs`). Not tried: a real TikTok or
Instagram account, or a real LIVE. The comparison found that the Python app kept the spoken lines of a LIVE in the program's folder,
while the page looks for them in the data folder: they were never heard. That is put right in both, and they are deleted after six hours.

The database was opened for each question and closed after it. The last to close it writes everything back into the file and waits
for the disk, which was most of the work of keeping one line of a chat. The Rust half now keeps one connection open while it runs
(`db::stay_open()`): on Linux a write takes 0.04 ms where it took 0.48, and a read half of what it did.

A Telegram account is all Rust, connection included (`rust/src/telegram/`, on `grammers-client`): it needs no other program. It
signs in with what the Python app kept, so nobody has to sign in again. One account, a made-up Telegram on the same computer:

| | Python | Rust |
| --- | --- | --- |
| Memory, nothing going on | 68 MB | 10 MB, the whole program |
| Memory after 20 messages | 106 MB | 16 MB |
| Processor, nothing going on | 0.03% of one core | 0.00% |
| Processor for one message, with what is remembered of it | 49 ms | 17 ms |

It makes the program 2.7 MB bigger.

A WhatsApp account is all Rust too (`rust/src/whatsapp/`, `src/bridge/whatsapp.rs`, on `whatsapp-rust`): no Node, no baileys. It is
linked from the Accounts page as before, with a code or the phone's camera, and its keys are one file, `config/whatsapp-<number>-auth/keys.db`.
Whoever has that file is that device, as it was with the folder of files before it; a backup has it. A number that was linked with the
Node runner goes on as the same device: its keys are read into the new file, and the old ones stay where they are. The other way
round it has to be linked again. One account, a made-up WhatsApp on the same computer:

| | Python and Node | Rust |
| --- | --- | --- |
| Memory, nothing going on | 73 MB and baileys | 20 MB, the whole program; 4 MB without its own code |
| Memory after 20 messages | 112 MB and baileys | 26 MB |
| Processor, nothing going on | 0.10% of one core | 0.00% |
| Processor for one message, with what is remembered of it | 22 ms and Node's | 16 ms |

It makes the program 10.5 MB bigger, 73 MB on Linux with the voices in it (26 MB packed). What it does that the Node runner didn't:
the persona sees pictures and hears voice notes, a message that is deleted or changed before the answer isn't answered as it was, and
what came while it was away is answered. Every message goes through the account's proxy, and with one that is wrong or gone it does
not connect at all.

**Not tried: the real WhatsApp.** The made-up one (`rust/examples/whatsapp_there.rs`) speaks the real protocol with the library's own
code: the handshake, the linking, the encryption of every message, files, groups, calls and being unlinked, with a number of its
own for each link. What it can't tell is whether the real one minds something. Its certificate is checked, and only a test that
names a made-up one leaves that out.

A Reddit account is all Rust as well (`src/bridge/reddit.rs`), in a real Chrome of its own that is driven by `src/chrome/`. It is the
Chrome or Edge the computer has, in a window of its own, with the folder that is its login; the one that was made by the Node runner goes on. One
account, a made-up Reddit on the same computer:

| | Python and Node | Rust |
| --- | --- | --- |
| Memory of the account, nothing going on | 52 MB and Node's 24 MB | 15 MB |
| Its Chrome, nothing going on | 166 MB | 148 MB |
| Processor, nothing going on | 0.07% of one core, and Chrome 0.8% | 0.00%, and Chrome 0.3% |
| Processor for one message | 203 ms and Node's 83 ms, Chrome 490 ms | 17 ms, Chrome 140 ms |
| Memory after three messages | 114 MB, and Chrome 161 MB | 21 MB, and Chrome 106 MB |
| From a message to its answer, typed at a person's pace | 28 s | 13 s |

What the page does inside is the same JavaScript as before: `scripts/page_tables.mjs` takes it, and the lists of what to look for,
out of `redditbot.js`, so there is one of each while both are there. Different on purpose:

- **Nothing pretends to be another browser.** The Node runner had a plugin (`puppeteer-extra-plugin-stealth`) that changes what a
  page can read of the browser. That isn't carried over: it is the computer's own Chrome, as it is.
- It waits for the list of chats to change instead of looking through it every 25 s, and the second tab is closed after use.
- The inbox is looked at every 2 to 4 minutes, comments are 20 to 60 minutes apart, and a subreddit that refuses it is left alone for a week.
- A Chrome that was closed or crashed is opened again. The Node runner took that for a login that was gone.
- When Reddit hides an account (only it can see what it says), everything public stops, and its owner is told. The Node runner only wrote it in the log.

What Node did wrong and does right now too, as both use the same code: an answer to a post went under its first comment, an
invitation could be accepted by the button for cookies, a button inside a post wasn't found, the words on buttons were read as part of a
message, and a code from an email never got to the sign-in. Worse, its first look at the inbox was its last message: that opened a second
tab, and Chrome draws nothing in the one behind, so a click in the chats waited for ever. A chat that was open on the page was never
read again either, as Reddit doesn't mark that one as unread, and a proxy with a password didn't work.

**Not tried: the real reddit.com with an account.** The made-up one (`tests/contract/reddit_there.py`) is drawn in the same shadow
roots and is what the 20 stories are played on.

An X account is the same (`src/bridge/x.rs`, `src/sites/x.rs`). What the two do alike is in one place, and is what the other Chrome
ones will use: a chat's messages, answers and pictures, reactions, pauses, Chrome that closed, signing in again (`src/bridge/desk.rs`,
`src/sites/seat.rs`). One account, a made-up X on the same computer:

| | Python and Node | Rust |
| --- | --- | --- |
| Memory of the account, nothing going on | 57 MB and Node's 73 MB | 15 MB |
| Its Chrome, nothing going on | 176 MB | 162 MB |
| Processor, nothing going on | 0.03% of one core, Node 0.07%, and Chrome 0.27% | 0.03%, and Chrome 0.23% |
| Processor for one message | 210 ms and Node's 87 ms, Chrome 430 ms | 20 ms, Chrome 160 ms |
| Memory after three messages | 92 MB and Node's 64 MB, and Chrome 177 MB | 20 MB, and Chrome 145 MB |
| From a message to its answer, typed at a person's pace | 24 s | 11 s |

Different on purpose, besides what is said of Reddit's above:

- Mentions are looked at every 10 to 20 minutes, their posts every 20 to 40, and who follows it every 45 to 90. The first look at
  mentions only notes what is there, so nothing old is answered.
- X doesn't say who a reaction is from. One that was known to be the account's own stays its own; Python takes it for somebody else's.
- `like_sent` and `repost_sent` work. The Node runner had them in its settings and did nothing with them.

What Node did wrong and does right now too: an answer, a like or a repost for a post that is itself a reply went to the post on top of
the page; a post's words or its picture could end up in the box of the page behind the window to write in; following back also followed people X
only suggests; reactions never showed on the Chats page; a picture somebody sent wasn't known as one; a chat with one person could be
taken for a group; emoji were lost, as X draws them as pictures, and the time was read as part of a message.

**Not tried: the real x.com with an account.** The made-up one is `tests/contract/x_there.py`, with 21 stories.

An Instagram account is the third of them (`src/bridge/instagram.rs`, `src/sites/instagram.rs`). One account, a made-up Instagram on
the same computer:

| | Python and Node | Rust |
| --- | --- | --- |
| Memory of the account, nothing going on | 57 MB and Node's 67 MB | 15 MB |
| Its Chrome, nothing going on | 131 MB | 95 MB |
| Processor, nothing going on | 0.03% of one core, Node 0.07%, and Chrome 0.30% | 0.00%, and Chrome 0.23% |
| Processor for one message | 520 ms and Node's 30 ms, Chrome 170 ms (the first one) | 20 ms, Chrome 127 ms |
| Memory after that | 85 MB and Node's 30 MB, and Chrome 119 MB | 21 MB, and Chrome 99 MB, after three |
| From a message to its answer, typed at a person's pace | 16 s, and never for the second one in a chat that is still open | 12 s |

Different on purpose, besides what is said of the other two above:

- Instagram says neither when a message was written nor, always, whose it is. What is new goes by the order on the page: whatever
  stands under the last message that is known.
- A group message is kept and shown on the Chats page when the account isn't named in it, and only not answered. The Node runner dropped it.
- A story is put up from a tab that is shown to the site as a phone's, as the website takes them from nowhere else. The Node runner did so too. That
  tab is closed after, and everything else is the computer's own Chrome, as it is.
- Pictures it is sent are only fetched from Instagram's own picture servers.

What Node did wrong and does right now too: pictures people sent were never looked at; an answer to a story never went; time spent
on Reels watched, liked and remembered nothing; following somebody back could follow people Instagram only suggests, and somebody
with a Message button was taken for followed already; a reaction, an answer or taking a message back could land on another message when
there was a day's name above it, and a like on a comment in place of the post; a reaction or what a message answers was read as part of its words,
so that it looked new once somebody reacted to it; taking a reaction back did nothing; and its own picture, sent without words, could be
taken for theirs and get an answer.

**Not tried: the real instagram.com with an account.** The made-up one is `tests/contract/insta_there.py`, with 27 stories. Its chats are
drawn in the two ways the real one is known to have had.

A TikTok account is the fourth (`src/bridge/tiktok.rs`, `src/sites/tiktok.rs`). What it does as Instagram does, like answering under its
own posts, watching what people it talks to put up, and scrolling a while, is written once for both (`src/bridge/habits.rs`). One account, a made-up
TikTok on the same computer:

| | Python and Node | Rust |
| --- | --- | --- |
| Memory of the account, nothing going on | 57 MB and Node's 75 MB | 18 MB |
| Its Chrome, nothing going on | 177 MB | 153 MB |
| Processor, nothing going on | 0.03% of one core, Node 0.20%, and Chrome 0.27% | 0.03%, and Chrome 0.23% |
| Processor for one message | 540 ms and Node's 40 ms, Chrome 150 ms (the first one) | 23 ms, Chrome 143 ms |
| Memory after that | 91 MB and Node's 70 MB, and Chrome 174 MB | 23 MB, and Chrome 163 MB, after three |
| From a message to its answer, typed at a person's pace | 21 s, and never for the second one in a chat that is still open | 12 s |

Its LIVEs, its own and the one it visits, each have a tab to themselves and go on beside the chats, so that nobody who writes to it waits for
a LIVE. Different on purpose, besides what is said of the others above:

- TikTok doesn't say which group a chat is. It has the id `ttg_` and the group's name, shortened. Node kept it under the id of whoever of
  them stood first, together with what that person wrote to the account themselves. What was kept of a group before stays there.
- Somebody's chat is only written in once the page says that it is theirs: by their username, or else by the name on their own page.
- A video in a message whose card doesn't say which one it is is opened to find out, over the chat, in a tab or in place of the page, whichever TikTok does.

What Node did wrong and does right now too: following somebody did nothing, as the button only takes a real click; somebody already followed was followed
again; and a chat where only the account had written was taken for its own.

**Not tried: the real tiktok.com with an account, nor a real LIVE.** The made-up one is `tests/contract/tiktok_there.py`, with 30 stories.

The window to sign in, when an X, Reddit, Instagram or TikTok account is added, is Rust's too (`src/signin.rs`), so adding one needs no
Node. It opens the computer's own Chrome at the site's own page, and a person signs in there; the app types nothing and sees no password. An account
that is signed in to again while it runs is stopped first and starts over on the new sign-in. When a site doesn't say who signed in, nothing is added: the
Node scripts then took the first profile the page had a link to, which could be anybody's. They don't any more. Reddit gives
one of the two cookies they waited for to visitors as well, as far as is known, so that one only counts once the page says who it is.
`tests/contract/signin_check.py` does it with a real Chrome and made-up sites: signing in, the same account again, cancelling, closing the
window, a site that doesn't say who it is.

Looking something up on a page that only works in a browser needs no Node either (`src/online/browser.rs`). That Chrome has a profile of its own with
nobody signed in, opens out of sight when a page needs it, and closes after three minutes without one. Nothing on a page can reach this computer or
the home network through it: every request is checked, each redirect again, and the names and addresses of a home are unknown to it, so that a page's
WebSocket doesn't get there. In the Node one it did, which is still so there. It writes in a page's search box and never in its password field, which the Node one could take
for it, and it waits for sites that show what they found without going to another page. `tests/contract/web_check.py` does this with a real
Chrome and a made-up web. Not tried: the real Google, and real sites.

| | Node helper | Rust |
| --- | --- | --- |
| Memory on top of the app, with an empty page open | 60 MB, and Chrome's 309 MB | 1 MB, and Chrome's 283 MB |
| Until the first page is asked for | 3.3 s | 0.05 to 0.3 s |
| Processor, nothing going on | 0.2% of one core | 0.0% |

`tests/contract/bridge_check.py` plays 124 stories to both, of WhatsApp, Snapchat, TikTok, Instagram, X, Reddit, Telegram and iMessage: messages,
voice notes, pictures and videos, calls that aren't taken, what a runner is started with, groups, pausing, ignoring, every command, replies that are stopped half way, models that fail, limits, sign-ins that are gone,
what WhatsApp's own runner would say among them. For Telegram both talk to the same made-up one
(`telegram_there.py`), which speaks its real protocol, and for iMessage to the same made-up Mac (`mac_there.py`), Python with its
real Node runner. What is sent, kept in the database, asked of the models, shown on the
pages and written in the log has to be the same. `LLMSELFBOT_OURS` says which platforms run in there (all but Discord and Minecraft
for now), and empty is none.

A command to an account goes through a file (`ipc/tg_commands_*.json`) that the panel, the control bot and the account itself all read,
change and write back. What one of them wrote while another was at it was lost, rarely, in the released app too. Both halves now hold the
same lock around it (`held()` in `app/utils/atomic.py`, `hold()` in `src/ipc.rs`), which the system lets go of when a program ends.
The Node runners now try again when Windows won't replace a file something is reading (`putInPlace()` in `runner_core.js`): an account
whose "ready" was lost that way stayed "starting" on the page.

Another 51 are about what only the Rust one does, on WhatsApp's own connection and in Reddit's Chrome most of all. On Telegram several messages in a row get one answer, a connection that breaks
is made again without losing what came meanwhile, and with a proxy everything goes through it. If the proxy is wrong or gone, it
does not connect at all, rather than showing Telegram the computer's own address. On iMessage a line the Mac refused is tried
again without sending the ones before it twice, and an account without a server or a password waits for one, where the runner
ended and was started again and again.

Signing in from the Accounts page (`rust/src/telegram/signin.rs`) is there too: the code, the password of two-step verification
(which is only ever proven, never sent or kept), and the proxy it goes through. The contract group `telegram_sign_in` does it with
the made-up Telegram, which checks the password the way the real one does. Not tried: an account that lives in another of
Telegram's data centres than the first one asked, which a made-up one can't have.

iMessage's accounts are in there both ways: through BlueBubbles on a Mac (`src/imessage/`, `src/bridge/imessage.rs`), and through
an iPhone, whose Shortcuts automation asks for each answer (`src/bridge/phone.rs`; its address, its QR code and the Mac's test are
`src/apple.rs`). Neither needs Node any more. Not tried: a real iPhone or a real Mac, only made-up ones. One account through a
made-up Mac on the same computer:

| | Python, and the Node runner | Rust |
| --- | --- | --- |
| Memory, nothing going on | 103 MB (44 and 60) | 10 MB, the whole program |
| Memory after 20 messages | 148 MB | 15 MB |
| Processor, nothing going on | 0.13% of one core | 0.00% |
| Processor for one message, with what is remembered of it | 35 ms | 17 ms |

It makes the program 0.6 MB bigger.

What differs on purpose: a model that won't load says why on the page, an account that is asked to start again is started
by the app and not by itself, and the lines that only draw a frame in the log are gone. Nothing sends the command
`update` any more, so that isn't there either.

## How it is built

- **One program, async tasks.** `tokio` with two worker threads. An account is a task, not a process: a crash in one is
  caught, logged and restarted as now. Heavy work (hearing, speaking, pictures, video) goes to a few low-priority threads
  that are only there while there is work.
- **Waiting, not polling.** Accounts, the panel and the tray talk through channels. Today they look at files in `ipc/`
  every 0.3 to 5 s. While both apps exist, the Rust side reads and writes the same files, so a part can move alone.
- **One database writer** that groups what comes in within a moment into one write. Reads stay paged.
- **The UI stays Svelte 5.** It is 82,000 lines that work, and it costs nothing while it is closed. It is built once,
  compressed (Brotli) at build time and embedded; pages load when opened. A closed window frees WebView2, where today it
  stays in memory behind the tray icon.
- **Heavy things load when needed** and go again: the hearing and voice models, Chrome, Node (Minecraft only).
- **Size against speed is measured,** `opt-level` 3 against `"s"`, on each part that matters, and written here.

### Moving over without breaking

1. **The current answers are written down first.** A script asks the Python app every route on a made-up data folder and
   keeps the answers (`tests/contract/`). The Rust app is asked the same and must answer the same. There are 338 routes:
   149 GET, 170 POST, 14 DELETE, a PUT, a PATCH and 3 WebSockets.
2. **The Rust program goes in front.** It serves the UI and the routes it already has, and passes the rest to the Python
   app behind it. So the app works after every step, and each step can be measured.
3. **A platform moves in one go:** its Rust task takes over its accounts, and its Python and Node files are deleted once it
   passes the same tests.
4. **Same files:** the data folder, `config.yaml`, `.env` and the database keep their form, so going back to the Python
   release always works. Tests only ever use copies.

## Choices that need the owner

Nothing here is started before an answer. The first line of each is what I would do.

### Discord (stage 4)

There is no well-used Rust library for user accounts. `serenity` and `twilight` are for bots. The ones for user accounts
are young and hardly used:

| | Last release | Downloads in 90 days |
| --- | --- | --- |
| `discord-user-rs` 0.7.0 | October 2026 | 254 |
| `dis_selfbot` 0.2.0 | December 2026 | 64 |
| `diself` 0.3.0 | March 2026 | 43 |

1. **A small client of our own** (recommended): the gateway, and only the requests and 14 events the app uses. The voice
   part does not have to be written: `songbird` 0.6.1 (October 2026) does Discord's voice, listening included, with DAVE
   through `davey`, and can be used without a bot framework.
2. Build on `discord-user-rs` and fix what is missing.
3. Keep Discord in Python, started only when there is a Discord account. Least work, and most of today's cost stays.

### Minecraft (stage 7)

1. **Keep mindcraft-ce, started only while a Minecraft account runs** (recommended). What it can do in the world is a big
   Node project of its own; only the app's side of it moves to Rust.
2. `azalea` 0.17 (December 2026), a Rust bot library that is alive, but it speaks one Minecraft version at a time (26.4 now)
   and has none of mindcraft's skills: those would have to be written again.

### Saying it is an AI

Today, a reply that says "I'm an AI" counts as a model refusing to answer: `core/engine.py` sends "wtf" or "??" in its
place, and `resources/instructions.txt` tells the persona never to say it. So someone who sincerely asks is told no.

The Rust engine follows the rule Call Bot has: if someone seriously asks, it says yes. The instructions end with that, and
a reply that says so goes out as it is. Real refusals ("I can't help with that") still get the short replacement. Python's
side is as it was, so nothing changes until the accounts are in Rust.

### Phones (stage 9)

Python runs there through Briefcase. `tauri` 2 builds the same Rust and Svelte for Android and iPhone. It gets a plan of its
own when the rest is done.

### The ones with a good library

| For | Library | Last release | Licence |
| --- | --- | --- | --- |
| Telegram accounts | `grammers-client` 0.12 | November 2026 | MIT or Apache-2.0 |
| WhatsApp | `whatsapp-rust` 0.9 | December 2026 | MIT |
| Discord's voice and DAVE | `songbird` 0.6.1, `davey` 0.2 | October, December 2026 | ISC, MIT |
| Driving Chrome | our own (`src/chrome/`), on `tokio-tungstenite` which is there already. `chromiumoxide` 0.9.1 does the same, but adds 3.8 MB and 67 packages to the program, and 85 s to every build | | |
| Requests that look like Chrome's, as `curl_cffi` does now | `wreq` 0.16 | November 2026 | Apache-2.0 |
| Web server | `axum` 0.8 | April 2026 | MIT |
| Database | `rusqlite` 0.44 | December 2026 | MIT |
| Window, tray | `wry` 0.58, `tao` 0.38, `tray-icon` 0.29 | November, December 2026 | MIT, Apache-2.0 |
| Hearing and speaking | `sherpa-onnx` 1.13.8, on purpose not newer | | Apache-2.0 |

All of them fit GPL-3.

## Order

1. Call Bot's leftovers, then calls through the Discord app inside the Python app (Windows only, picked per account, next to
   the current way). Built; still to try on a real call, and Call Bot's own window goes after that.
2. The stages below, one at a time.

## Every module

### 1. The base

Folders, settings, database, logs, accounts, the web server with the UI inside. 14,861 lines today.

| Rust part | With | Replaces | State |
| --- | --- | --- | --- |
| keys, preferences | own reader, `src/env.rs`, `src/keys.rs`, `src/prefs.rs` | `web/envfile.py`, `web/routes/env_routes.py`, `web/routes/prefs_routes.py`, the lists of `utils/credentials.py` | same answers |
| settings | `saphyr-parser` with Python's older YAML rules on top, and an own writer: `src/yaml.rs`, `src/config.rs`, `src/settings_io.rs`. What there is to set comes from the Python app's lists (`scripts/shared_tables.py`) | `utils/configstore.py`, `web/schema.py`, `web/descriptions.py`, `web/settings_io.py`, `web/routes/config_routes.py` | same answers |
| the start | the folders, what a new one begins with, a backup put back, one copy of the app at a time, old folders of the exe: `src/start.rs`, `src/paths.rs` | `utils/paths.py`, `utils/helpers.py`, `utils/atomic.py`, `utils/credentials.py`, `utils/socials.py`, `utils/proxies.py`, `utils/tempsweep.py` | same files and tables in new, older and half changed data folders (`tests/contract/start_check.py`). Python still does it, until the app starts with Rust. `utils/setup.py` asks its questions in a console and nothing starts it: it goes with Python |
| db | `rusqlite` (SQLite built in): the same file, tables and indexes, one writer that groups its writes | `utils/db.py`, `utils/chatlog.py`, `utils/usage.py` | same tables, made and brought up to date as before, in `src/db.rs`. What only Discord writes (whom it still owes an answer, its channels) comes with it |
| chats | reading and searching what was kept: `src/chats/log.rs`. The waiting list, calls, a TikTok LIVE, and what an account says happened: `src/chats/mod.rs`. What the page asks of an account: `src/chats/page.rs` | the reading half of `utils/chatlog.py`, the Chats page's part of `web/routes/chat_routes.py` | same answers, the same questions to the accounts and the same list after everything that can happen in a chat, with pretend accounts (`tests/contract/talk.py`). The cards of shared links are Python's until the platforms move. One thing on purpose: an account that is not running is not waited for, and is not left a command it would do whenever it starts |
| stats, looks | `src/stats.rs`, `src/people.rs`, `src/appearance.rs` | `web/routes/stats_routes.py`, `web/routes/appearance_routes.py` | same answers, asking an account that runs included |
| logs | `src/logs.rs`: the same file, and the panel's live log over a WebSocket | `web/logbus.py`; `utils/logger.py`, `utils/error_notifications.py`, `utils/apihealth.py` | same answers; what a provider refuses is in `src/health.rs`, which the pages still in Python tell theirs. An account in Rust writes its lines straight into the log, and what the owner is told of goes the same way as before |
| accounts | today one async task that waits for each process, `src/workers.rs`, and the files in `ipc/`, `src/ipc.rs`; then the accounts themselves as tasks, with messages between them | `web/supervisor.py`, `core/ipc.py`, `core/launcher.py`, `core/inprocess.py`, `web/live.py`, `web/attention.py`, `utils/procs.py`, `platforms/registry.py`, `utils/device.py`, `utils/compat.py`, `cli.py`, `version.py`, `utils/binaries.py`, `utils/tls.py`, `utils/ratelimit.py` | same answers for `web/supervisor.py`, `core/ipc.py`, what `platforms/registry.py` lists, `utils/device.py` (`src/device.rs`) and `utils/binaries.py` (`src/programs.rs`); the rest not started |
| people | `src/people.rs`, `src/memory.rs` | `web/routes/people_routes.py`, `utils/snappeople.py`, `utils/memory.py` | same answers for the card behind a name; what is remembered is read, not written yet |
| web | `axum`; the Svelte UI embedded already compressed | `web/server.py`, `web/routes/status_routes.py`, `web/routes/account_routes.py`, `web/routes/health_routes.py`, `web/routes/chat_routes.py` | being written: the page, the accounts with their cards (`src/cards.rs`), adding, changing and taking them out (`src/slots.rs`, `src/address.rs`), what is stopping the bot (`src/health.rs`), and passing the rest on. The Chats page has a row of its own |

### 2. The AI

Providers and their keys, hearing, speaking, pictures, models on this computer. 12,408 lines today.

| Rust part | With | Replaces | State |
| --- | --- | --- | --- |
| providers and models | `reqwest` with `rustls`, trusting what the computer trusts: `src/http.rs`. Who there is, their keys and the plan: `src/providers.rs`, `src/own.rs`. The page: `src/models.rs`, `src/usage.rs`, `src/left.rs`. The built-in ones come from the Python app's lists (`src/providers.json`) | `utils/providers.py`, `utils/ownproviders.py`, `utils/groqmodels.py`, `utils/whatsleft.py`, `utils/usage.py`, `web/routes/models_routes.py` | same answers, and the same questions to the providers (`tests/contract/internet.py` stands in for them) |
| replies | the same order of keys, models and fallbacks: `src/ai.rs`. What to remember, languages, summaries: `src/tasks.rs`. A picture on its way to a model: `src/pictures.rs`. Counting: `src/usage.rs` | `utils/ai.py`, `utils/usage.py` | same results, the same questions to the providers and the same counts, in 41 made-up situations (`tests/contract/ai_check.py`): limits, refused keys, a model that is down, thinks too long or has no room. Used by nothing yet: that comes with the accounts |
| local models | the same servers (Ollama, llama.cpp, LM Studio), found and started only when asked: `src/local/servers.rs`. Downloads: `src/local/pulls.rs`, `src/local/files.rs`. What goes wrong with one and its way out: `src/local/fix.rs`. The search: `src/local/search.rs`. What this computer can hold: `src/local/machine.rs` | `utils/localai.py`, `utils/localfix.py`, `utils/hfsearch.py`, `web/routes/local_routes.py` | same answers, the same programs started and the same questions to them, with made-up servers (`tests/contract/nearby.py`, `tests/contract/programs.py`); not tried with real ones yet. The pages still in Python hear from Rust which server is where |
| speech | the providers' own APIs, for voice messages and a call's lines: `src/speech.rs`. WAV and speeds: `src/sound.rs`. Trying a voice and timing a call's turn: `src/calls.rs`. This computer's voice: `sherpa-onnx` 1.13.8, as in Call Bot, in a program of its own (`src/voice.rs`) that `src/onboard.rs` starts when it is needed and ends five minutes after | `utils/tts.py`, `utils/tts_trigger.py`, `voice/speech.py`, `voice/speak.py`, `voice/onboard.py`, `voice/voices.py`, `voice/vad.py`, `voice/audio.py` | the providers': same sound, same questions and same counts in 32 made-up situations, never tried with a real one. This computer's voice: tried with the real models, which hear what it says (`tests/contract/voice_check.py`). Fetching its models and the live try-out on the Calls page are Python's, as its calls still need the Python engine |
| pictures | `image`, `jpeg-decoder` (it reads a big photo small), `jpeg-encoder`, `libwebp-sys` (to write a WebP), `heifer` (HEIC and AVIF, in plain Rust), `zip`; `ffmpeg` stays a program fetched when a video needs it, and reads PSD, JPEG 2000, JPEG XL, DDS, EXR, SGI and PCX too. The page, small copies, stills, playing, descriptions, deleting: `src/gallery.rs`, `src/videos.rs`. Filters: `src/looks.rs`. Captions, the time and emoji on them: `src/touches.rs`, with `ttf-parser` and `ab_glyph_rasterizer` for the letters. Adding, zips and what goes on behind the page's back: `src/adding.rs`. Converting: `src/convert.rs`. What a model is asked about one: `src/captions.rs` | `utils/pictures.py`, `utils/looks.py`, `utils/picdupes.py`, `utils/imageimport.py`, `utils/videos.py`, `utils/videowatch.py`, `web/routes/media_routes.py` | those: same answers, the same ids and the same questions to ffmpeg. What a picture boils down to is kept in `cache/pictures.json`, so a photo is read once and not at every start. The 24 filters and making one smaller give what Pillow gives, to the last pixel (`tests/contract/looks_check.py`). Adding, videos, zips, describing and the filters for new ones: same answers, the same files but for how tightly a JPEG is packed, and the same questions to the models (`tests/contract/sent.py` has what is sent). HEIC was tried with files made by `pillow_heif`, not with ones straight from a phone. What it adds to a picture as it sends it is asked, placed and sized the same. Emoji come out the same but for a shade here and there. Letters keep the spacing of the font, as on a phone, where Pillow moves each one onto whole dots, so a line can be a few dots longer or shorter |

### 3. How it behaves

Personas, memory, moods, timing, typing, the web. 7,798 lines today.

| Rust part | With | Replaces | State |
| --- | --- | --- | --- |
| how it writes | plain Rust: `src/manner.rs` (typing, waiting, reactions, slips, splitting, moods), `src/careful.rs` (careful mode), `src/hours.rs` (night hours and time zones, a 9 KB table in place of a library), `src/dice.rs` (chance) | `utils/behavior.py`, `utils/humanize.py`, `utils/split_response.py`, `utils/mood.py`, `utils/languages.py`, `utils/stealth.py` | the same on 38,000 made-up texts and settings with the same luck (`tests/contract/manner_check.py`). Used once the accounts are in Rust. Left: a browser account's own settings in careful mode (stage 6) |
| engine | plain Rust: `src/engine.rs`, its Minecraft invitations `src/minecraft.rs` | `core/engine.py`, the rule and the invitation of `platforms/minecraft/link.py` | the same replies, the same questions to the models, the same things remembered and counted, over 19 made-up conversations (`talks...` in `tests/contract/ai_check.py`), but for one thing on purpose: see "Saying it is an AI" below. Links people send are read and things are looked up, as in the row "the web". Used once the accounts are in Rust. Left: the TikTok, Instagram and Snapchat videos people send (stage 6) |
| personas | same files: `src/personas.rs`, their pages `src/cast.rs` | `utils/personas.py`, `web/routes/persona_routes.py` | same answers and the same files |
| memory | plain Rust, same tables: `src/memory.rs`. What they talked about: `src/summary.rs` | `utils/memory.py`, the Memory page's part of `web/routes/chat_routes.py` | the page: same answers, and the accounts that run hear of every change. Learning while it talks is in the engine |
| a persona from chats | plain Rust: reading the exports `src/exports.rs`, the rest `src/from_chats.rs` | `utils/chatpersona.py`, `utils/chatexports.py`, `web/routes/fromchats_routes.py` | same answers, the same questions to the model and the same persona. Every kind of export is also compared on 11,000 made-up ones (`tests/contract/exports_check.py`) |
| the web | the HTTP client, an own HTML reader that reads a page as Python's does (`src/html.rs`), Chrome only when a page needs it (`src/online/browser.rs`): `src/online/` | `utils/web/__init__.py`, `utils/web/agent.py`, `utils/web/browser.py`, `utils/web/freetime.py`, `utils/web/guard.py`, `utils/web/journal.py`, `utils/web/links.py`, `utils/web/lookup.py`, `utils/web/page.py`, `utils/web/search.py`, `web/routes/web_routes.py` | same answers, the same pages opened, the same questions to the models and the same things remembered, over the made-up outings in `tests/contract/ai_check.py` (`web...` and `talks-web...`), and 3,000 made-up pages read the same. What needs a browser is done without Node, with a real Chrome in `tests/contract/web_check.py`. The free time runs in Rust when it is in front. Not tried on real sites yet |
| Ask box, MCP | the ten tools: `src/apptools.rs`. The box: `src/ask.rs`. What the tools say of themselves, what is locked and how the box is told to use them come from the Python app's lists (`src/tools.json`) | `utils/apptools.py`, `utils/appchat.py`, `utils/mcpserver.py`, `web/routes/apptools_routes.py` | same answers, the same settings written and the same questions to the models, with ones that take tools and ones that don't. The program an AI app starts is this one with `--mcp` (`src/mcp.rs`), line for line the same (`tests/contract/mcp_check.py`), answering after 3 ms instead of 58, with 1.3 MB of its own memory instead of 13.6. What the Connect page tells an AI app to start is still the Python one, until the app is this program |

### 4. Discord, voice channels included

See the choices above. 11,027 lines today.

| Rust part | With | Replaces | State |
| --- | --- | --- | --- |
| discord | see the choices | `platforms/discord_runner.py`, `cogs/management.py`, `cogs/general.py`, `cogs/error_handler.py`, `utils/session.py`, `utils/discord_browser_login.py`, `utils/voice_send.py`, `utils/voicepeople.py`, `platforms/snapchat/discord_token.js` | not started |
| calls | `songbird`'s voice driver alone (no bot framework needed), with `davey` for DAVE; Call Bot for the Discord app | `voice/__init__.py`, `voice/discord.py`, `voice/session.py`, `voice/persona.py`, `voice/fake.py`, `voice/engines/__init__.py`, `voice/engines/base.py`, `voice/engines/cascade.py`, `voice/engines/realtime.py`, `web/routes/call_routes.py`, `voice/discordapp.py`, `web/routes/callapp_routes.py` | Call Bot done, the rest not started |

### 5. Telegram, then WhatsApp

2,474 lines today.

| Rust part | With | Replaces | State |
| --- | --- | --- | --- |
| telegram | `grammers-client` | `platforms/telegram/__init__.py`, `platforms/telegram/client.py`, `platforms/telegram/people.py`, `platforms/telegram/signin.py` | same answers |
| whatsapp | `whatsapp-rust` | `platforms/whatsapp/__init__.py`, `platforms/whatsapp/link.py`, `platforms/snapchat/whatsapp_link.js`, `platforms/snapchat/whatsapp_runner.js`, `platforms/snapchat/whatsappbot.js`, `web/routes/whatsapp_routes.py` | its accounts, its pages (`src/socials.rs`), linking and the connection: there, not tried with the real one |

Reading WhatsApp's protocol for this showed that in the released app an account could not be linked at all, and never came back after its
connection dropped. A code was asked for before the connection was open, with a name for the computer that WhatsApp refuses, and after
the phone agreed WhatsApp wants a second connection that was never made. People whose number WhatsApp hides (`@lid`) were ignored, and an
@ at the account in a group didn't count as its name. That is put right in the Node runner too. It is tested with a stand-in that
insists on the same things (`tests/whatsapp_connection.mjs`; the old runner fails it), **not yet with the real WhatsApp**.

### 6. The Chrome window ones

Snapchat, Instagram, TikTok, X, Reddit. The Node part goes; what runs inside the page stays JavaScript. 30,166 lines today.

| Rust part | With | Replaces | State |
| --- | --- | --- | --- |
| bridge | a task for each account: `src/bridge/`, with what the Chrome ones share in `src/bridge/desk.rs` and `src/sites/seat.rs`. The files and the socket stay while the runners are Node | `platforms/snapchat_bridge.py`, `platforms/snapchat/runner_core.js`, `platforms/snapchat/log.js`, `platforms/snapchat/sitewatch.js`, `utils/snappeople.py` | same answers for all of them. |
| chrome | `src/chrome/`, `src/way.rs`, `src/sites/mod.rs`, `src/bridge/web.rs` | `platforms/snapchat/browser.js`, `platforms/snapchat/webbrowser.js`, `utils/browser_signin.py`, `utils/mailcodes.py`, `web/routes/mail_routes.py` | reading codes from the mailbox, and the mailboxes in Settings: same answers. Opening a Chrome, its pages, keys, mouse and files: done, for all but Snapchat. The window to sign in (`src/signin.rs`): done, for all but Snapchat, which has none. Reading a web page with it (`src/online/browser.rs`): done |
| snapchat | chrome | `platforms/snapchat/snapbot.js`, `platforms/snapchat/snapchat_runner.js` | the runner is still Node's, behind the Rust bridge |
| instagram | chrome | `platforms/snapchat/instagrambot.js`, `platforms/snapchat/instagram_runner.js`, `platforms/snapchat/instagram_login.js`, `platforms/snapchat/instagram_probe.js`, `utils/instagram_signin.py`, `utils/instagramlinks.py`, `utils/instagramsocial.py`, `utils/instagramwatch.py`, `web/routes/instagram_routes.py` | all of it in Rust, without Node: the account (`src/bridge/instagram.rs`), what it does on the site (`src/sites/instagram.rs`), watching what is there (`src/clips/instagram.rs`), the window to sign in (`src/signin.rs`), its pages (`src/socials.rs`) and the card of a link (`src/feeds.rs`) |
| tiktok | chrome | `platforms/snapchat/tiktokbot.js`, `platforms/snapchat/tiktok_runner.js`, `platforms/snapchat/tiktok_login.js`, `platforms/snapchat/tiktok_probe.js`, `utils/tiktok_browser_login.py`, `utils/tiktoklinks.py`, `utils/tiktoksocial.py`, `utils/tiktokwatch.py`, `utils/livecohost.py`, `web/routes/tiktok_routes.py`, `web/routes/livedemo_routes.py` | all of it in Rust, without Node: the account (`src/bridge/tiktok.rs`), LIVEs included (`src/bridge/live.rs`), what it does on the site (`src/sites/tiktok.rs`), watching what is there (`src/clips/`), the window to sign in (`src/signin.rs`), its pages (`src/socials.rs`), the card of a link (`src/feeds.rs`) and the LIVE to practise on (`src/practice.rs`). A Groq voice picked under Models is used on the practice LIVE and in voice notes; Python only knows the one in Settings |
| x | chrome | `platforms/snapchat/xbot.js`, `platforms/snapchat/x_runner.js`, `platforms/snapchat/x_login.js`, `platforms/snapchat/x_probe.js`, `utils/x_signin.py`, `utils/xsocial.py`, `utils/xwatch.py`, `web/routes/x_routes.py` | all of it in Rust, without Node: the account (`src/bridge/x.rs`), what it does on the site (`src/sites/x.rs`), the window to sign in (`src/signin.rs`), its pages (`src/socials.rs`) and the card of a link (`src/feeds.rs`) |
| reddit | chrome | `platforms/snapchat/redditbot.js`, `platforms/snapchat/reddit_runner.js`, `platforms/snapchat/reddit_login.js`, `platforms/snapchat/reddit_probe.js`, `utils/reddit_signin.py`, `utils/redditsocial.py`, `utils/redditwatch.py`, `web/routes/reddit_routes.py` | all of it in Rust, without Node: the account (`src/bridge/reddit.rs`), what it does on the site (`src/sites/reddit.rs`), the window to sign in (`src/signin.rs`), its pages (`src/socials.rs`) and the card of a link (`src/feeds.rs`) |

### 7. iMessage and Minecraft

7,863 lines today.

| Rust part | With | Replaces | State |
| --- | --- | --- | --- |
| imessage | HTTP and a WebSocket to BlueBubbles, and the iPhone relay | `platforms/snapchat/imessage_runner.js`, `platforms/snapchat/bluebubbles.js`, `utils/bluebubbles.py`, `web/routes/relay_routes.py` | same answers, through a Mac and through an iPhone |
| minecraft | see the choices | `platforms/minecraft/__init__.py`, `platforms/minecraft/agent_hooks.mjs`, `platforms/minecraft/brain.py`, `platforms/minecraft/install.py`, `platforms/minecraft/link.py`, `platforms/minecraft/minecraft_runner.mjs`, `platforms/minecraft/ms_signin.mjs`, `platforms/minecraft/ms_signin.py`, `platforms/minecraft/ms_skin.mjs`, `platforms/minecraft/persona.py`, `platforms/minecraft/playgoal.py`, `platforms/minecraft/profile.py`, `platforms/minecraft/proxy_connect.mjs`, `platforms/minecraft/skin_change.py`, `platforms/minecraft/skins.py`, `platforms/minecraft/viaproxy.py`, `platforms/minecraft/worker.py`, `web/routes/minecraft_routes.py` | not started |

### 8. The rest of the app

8,778 lines today.

| Rust part | With | Replaces | State |
| --- | --- | --- | --- |
| telegram control bot | the HTTP client: `src/control/mod.rs` (reading, alerts), `commands.rs`, `pictures.rs`, `api.rs` (the Bot API), `page.rs` (its page). The commands and the help come from the Python app's list | `telegram_bot/telegram_controller.py`, `telegram_bot/commands.py`, `web/routes/telegram_routes.py` | same answers, with a made-up Telegram (`tests/contract/bot_there.py`). Not tried: the real one |
| community | the HTTP client: `src/community/mod.rs` (the catalog, adding, updating, sharing, moderating), `src/community/rules.rs` (what a profile may hold), `src/community/github.rs` (GitHub, and signing in to it) | `utils/community.py`, `utils/community_rules.py`, `utils/ghhttp.py`, `utils/github_signin.py`, `web/routes/community_routes.py` | same answers, with a made-up GitHub (`tests/contract/community.py`), and the same 23,000 answers about the rules (`tests/contract/rules_check.py`). Not tried: the real GitHub |
| system page | plain Rust: `src/system.rs`. Backups: `src/kept.rs`. Fetching ffmpeg, Opus and the browser packages: `src/programs.rs`. What works on this device: `src/device.rs`, from the Python app's list (`scripts/shared_tables.py`) | `web/routes/system_routes.py`, the looking half of `core/update.py` | same answers, on ten made-up kinds of device. Restarting the app and putting an update in place are not started: they belong to whoever owns the process |
| window, tray | `wry` and `tao` (the same WebView2 as now), `tray-icon`; Inno Setup stays | `desktop.py`, `tray.py`, `utils/backdrop.py` | not started |

Community profiles are checked twice: on GitHub, by `community/scripts`, and in the app before one is added. The check on GitHub stays
the Python it is, so the Rust one has to say the same, and `rules_check.py` asks both. The comparison found that the Python app answered
a bare 500 when GitHub went away while pictures were sent, or when a video could not be read: both say why now. A setting a profile may
not bring was listed as one that an update would change; it isn't any more.

The Telegram control bot is a task of the Rust half too, and no program of its own. `tests/contract/control_check.py` sends both bots the
same messages, pictures, files and presses on buttons, with pretend accounts behind them: 28 stories, some 500 messages. What a person
would see, what is asked of the accounts and what is left on the disk has to be the same, and the made-up Telegram turns away what the
real one would. `tests/test_workers.py` has it in the app: an account that keeps crashing is told of, and a token taken back stops it.

| | Python | Rust |
| --- | --- | --- |
| Memory, nothing going on | 56 MB | 5.5 MB as a program of its own, less inside the app |
| Processor for one command | 2.2 ms | 0.2 ms |

The comparison found these in the Python app, and they are put right in both. A name or a text with one `_` or `*` in it made Telegram
refuse the whole answer, and the bot said nothing. A picture that couldn't be fetched was answered with an address that has the bot's
token in it. `/instructions` was in the menu and did nothing. `/account` said Snapchat for X, Reddit and WhatsApp. `/config`, `/status`
and `/mood` showed everyone's settings where the account's persona has its own. A database over 50 MB, which Telegram doesn't take, was
answered with nothing. When Telegram says to wait, the answer is sent after that instead of never. `/clear` deletes a hundred messages
at a time, where it asked for each.

### 9. Android and iPhone

`mobile/` (660 lines) stays on Briefcase and Python until the rest is done.

### What is not a module

`webui/` stays. `tests/` stays as the check for both apps until a part's Python is deleted; its Rust tests sit next to the
Rust code. `community/` runs on GitHub, not in the app, and stays Python. `packaging/` shrinks to the installer script.

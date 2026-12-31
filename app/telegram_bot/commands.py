"""The Telegram controller's commands, in one place.

The controller registers them as the "/" menu Telegram shows, and the panel
lists them on its Telegram page so they can be found without opening
Telegram and scrolling a menu. Plain data, so the panel can read it without
importing python-telegram-bot.
"""

# (group, [(command, what it does)]), in the order they are shown.
GROUPS = [
    ("Getting around", [
        ("start", "Show the commands (/start snapchat for Snapchat's)"),
        ("help", "Show the command list"),
        ("account", "Show or switch the account commands go to"),
        ("status", "How the account is doing"),
        ("ping", "Check the controller is running"),
    ]),
    ("Replies", [
        ("pause", "Pause or resume replies"),
        ("reply", "Reply now: check, all, or a user's ID"),
        ("wipe", "Clear the conversation history"),
        ("mood", "See or set the mood"),
        ("toggledm", "Discord: replies in DMs on or off"),
        ("togglegc", "Discord: replies in group chats on or off"),
        ("toggleserver", "Discord: replies in servers on or off"),
        ("toggleactive", "Discord: replies in one channel on or off"),
    ]),
    ("People", [
        ("pauseuser", "Stop replying to someone"),
        ("unpauseuser", "Start replying to someone again"),
        ("ignore", "Ignore someone, or stop ignoring them"),
        ("persona", "Set or clear someone's own persona"),
        ("analyse", "A read of someone from their messages"),
        ("leaderboard", "Who talks to it most"),
        ("addfriend", "Discord: send a friend request"),
    ]),
    ("Persona and settings", [
        ("prompt", "See or set the instructions"),
        ("instructions", "Upload a new instructions.txt"),
        ("getinstructions", "Download instructions.txt"),
        ("config", "See or change a setting"),
        ("getconfig", "Download config.yaml"),
        ("setconfig", "Upload a new config.yaml"),
        ("reload", "Reload the instructions and settings"),
        ("getdb", "Download the memory database"),
    ]),
    ("Pictures", [
        ("imagels", "Browse the pictures"),
        ("imageupload", "Add pictures"),
        ("imagedownload", "Download a picture by number"),
        ("imagedesc", "Set a picture's description"),
        ("imagedelete", "Delete a picture by number"),
        ("imagedeleteall", "Delete every picture"),
    ]),
    ("Discord profile", [
        ("setstatus", "Set the custom status"),
        ("bio", "Set the bio"),
        ("pfp", "Change the profile picture"),
        ("banner", "Change the banner"),
    ]),
    ("TikTok", [
        ("visit", "TikTok: join someone's LIVE (/visit @name, /visit leave)"),
        ("foryou", "TikTok: scroll For You for a few minutes"),
    ]),
    ("Instagram", [
        ("reels", "Instagram: scroll Reels for a few minutes"),
        ("story", "Instagram: watch someone's story, or answer it"),
        ("note", "Instagram: set its Note"),
    ]),
    ("Minecraft", [
        ("mc", "Minecraft: what it is doing; /mc say, /mc do, /mc go <server>, /mc home, /mc leave, /mc join"),
    ]),
    ("Voice", [
        ("join", "Discord: join a voice channel"),
        ("leave", "Discord: leave voice"),
        ("autojoin", "Discord: join voice on start"),
        ("call", "Discord: be in its channel, ready to talk"),
        ("hangup", "Discord: end the call it is on"),
    ]),
    ("The app", [
        ("restart", "Restart the bot"),
        ("shutdown", "Shut the bot down"),
        ("update", "Update to the latest version"),
    ]),
]


# /help, as Telegram's MarkdownV2 has it. A section is between two lines of these.
_LINE = "`" + "─" * 29 + "`"
_HELP = """`─────────────────────────────`
  🌙  *AI*
  /pause \u2014 pause / unpause AI responses
  /pauseuser \\<user\\> \u2014 stop responding to a user
  /unpauseuser \\<user\\> \u2014 resume responding to a user
  /persona \\<user\\> \\[text\\] \u2014 set / clear / show a per\\-user persona
  /wipe \u2014 clear conversation history
  /analyse \\<user\\> \u2014 psychological read of a user
`─────────────────────────────`
  💬  *Replies*
  /reply \\<user\\> \u2014 manually reply to a user \\(also: /response\\)
  /reply check \u2014 show users with unread messages
  /reply all \u2014 respond to all users with unread messages
`─────────────────────────────`
  ⚙️  *Instructions & Config*
  /prompt \\[text\\] \u2014 view / set / clear instructions
  /instructions \u2014 upload a new instructions\\.txt
  /getinstructions \u2014 download current instructions\\.txt
  /config \u2014 view full config \\(all sections\\)
  /config \\<key\\> \\<value\\> \u2014 edit a config value
  /getconfig \u2014 download config\\.yaml
  /setconfig \u2014 upload a new config\\.yaml
`─────────────────────────────`
  📡  *Channels*
  /toggleactive \\<id\\> \u2014 toggle a channel as active
  /toggledm \u2014 toggle DM responses
  /togglegc \u2014 toggle group chat responses
  /toggleserver \u2014 toggle server mention\\/reply responses
  /ignore \\<user\\> \u2014 ignore / unignore a user
`─────────────────────────────`
  🎙️  *Voice*
  /join \\<id\\/link\\> \u2014 join a voice channel
  /leave \u2014 leave the current voice channel
  /autojoin \\<id\\/link\\> \u2014 auto\\-join a voice channel on startup
  /autojoin off \u2014 disable auto\\-join
`─────────────────────────────`
  🖼️  *Images*
  /imagels /imagelist \u2014 list all pictures with descriptions
  /imageupload \u2014 upload picture\\(s\\) \\(attach file \u2014 auto\\-analysed\\)
  /imagedownload /imagedl \\<n\\> \u2014 download a picture by number
  /imagedelete \\<n\\> \u2014 delete a picture by number
  /imagedesc \\<n\\> \\<text\\> \u2014 manually set an image's description
  /imagedeleteall \u2014 delete all pictures
`─────────────────────────────`
  🎭  *Profile & Status*
  /setstatus \\[emoji\\] \\[text\\] \u2014 set a custom status
  /bio \\[text\\] \u2014 set profile bio
  /pfp \\<url\\> \u2014 change profile picture
  /banner \\<url\\> \u2014 change profile banner
  /mood \\[name\\] \u2014 view or set current mood
`─────────────────────────────`
  🛠️  *System*
  /addfriend \\<user\\_id\\> \u2014 send a friend request by user ID
  /reload \u2014 reload all cogs \\+ instructions
  /restart \u2014 restart the bot
  /shutdown \u2014 shut down the bot
  /update \u2014 update to latest release
  /update main \u2014 update to latest commit
  /getdb \u2014 download memory database
  /leaderboard \\[f\\] \u2014 show top users \\(e\\.g\\. /leaderboard 3d / 1w\\)
  /ping \u2014 check controller is running"""
# What only Discord has: whole sections, and the lines of others.
_DISCORD_SECTIONS = ("*Channels*", "*Voice*", "*Profile & Status*")
_DISCORD_LINES = ("/addfriend",)
_BEHAVIOUR = """  🎭  *Behaviour*
  /mood \\[name\\], view or set current mood
  /ignore \\<user\\>, ignore / unignore a user
_Voice, profile edits, channel toggles & friend requests are Discord\\-only\\._"""


def help_lines(discord: bool = True) -> list[str]:
    """What /help shows under its first line: everything for Discord, and what works there for the others."""
    if discord:
        return _HELP.split("\n")
    sections = [s for s in _HELP.split(_LINE + "\n")[1:] if not any(t in s.split("\n")[0] for t in _DISCORD_SECTIONS)]
    lines = [line for s in sections for line in [_LINE, *s.rstrip("\n").split("\n")] if not any(c in line for c in _DISCORD_LINES)]
    return [*lines, _LINE, *_BEHAVIOUR.split("\n")]


def menu() -> list[tuple[str, str]]:
    """Every command in order, for Telegram's "/" menu."""
    return [pair for _, pairs in GROUPS for pair in pairs]


def as_json() -> list[dict]:
    """The groups as the panel reads them."""
    return [{"group": name, "commands": [{"name": c, "does": d} for c, d in pairs]}
            for name, pairs in GROUPS]

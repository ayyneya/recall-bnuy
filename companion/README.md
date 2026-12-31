# ow-presence

Shows Overwatch in Discord while the game runs: "Playing Overwatch", whether you are in the menus or in a match, the
match timer, how many are in your group's voice chat, and, if you want, your name, rank and last session with a
button to your career profile.

It is a small program that runs in a terminal beside the game. It finds the running game, reads the voice-chat lines
of the game's own `Overwatch.log`, and tells the Discord app on the same computer what to show. It never writes in
the game's folders and never touches the game.

It is a port of the Discord feature of [Recall](https://github.com/AsherJN/recall) (`app/Sources/Discord/` in this
repository), made to run without Recall, on macOS, Windows and Linux. The name is a working name.

## Install and run

There are no downloads yet. Build it (see [Build](#build)), then:

```sh
ow-presence
```

Start it before or after the game, and Discord whenever you like. While no game runs it looks for one every three
seconds and does nothing else. Ctrl-C takes the card down and quits. Only one runs at a time: a second start says so
and exits.

If you play through Recall, turn Recall's own Discord activity off first, or both show a card.

If the card doesn't show: `ow-presence status` tells whether the game, its log and Discord are found, and
`ow-presence --dry-run --verbose` prints what would be sent. Discord's Settings › Activity Privacy must allow sharing
your activity.

## Commands

`ow-presence` or `ow-presence run` runs the program. Options given here are for this run only and are not saved; a
`level` or `log` command given while it runs takes their place.

| Option | |
| --- | --- |
| `--level basic\|live\|full\|custom` | The level for this run |
| `--log <file>` | Use this `Overwatch.log` instead of looking for one |
| `--dry-run` | Print each card as a line of JSON instead of telling Discord (`null`: the card came down) |
| `--verbose` | Tell events and states on stderr (never names) |
| `--home <dir>` | Keep all files in this folder (the same as `OW_PRESENCE_HOME`) |

These change the settings file and return at once. A running `ow-presence` picks the change up within a few seconds.

| Command | |
| --- | --- |
| `level basic\|live\|full\|custom` | How much the card tells (below) |
| `on`, `off` | The card, without quitting. Off while the game runs: the card comes down, the session is still counted |
| `tag <Name#1234>`, `tag --remove` | Your BattleTag, for `full` and `custom` |
| `card list` | The cards, the one in use marked `*` |
| `card use <id or name>` | The card `custom` shows |
| `card add <share code>` | A card someone shared |
| `card code <id or name>` | A card's share code |
| `card remove <id or name>` | |
| `log <file>`, `log --auto` | Where `Overwatch.log` is, or look for it again |

These only tell, or act once:

| Command | |
| --- | --- |
| `status` | The settings, whether the game runs, where its log is, whether Discord is there |
| `where` | Every place the log is looked for, and which are there |
| `export [file]` | The sessions as CSV, into Downloads without a file |
| `erase --yes` | Forget the sessions and what was kept of the profile |
| `erase --everything --yes` | Also the settings: removes all of this program's files |
| `--help`, `--version` | |

## The four levels

| Level | The card |
| --- | --- |
| `basic` | Playing, and for how long. The log isn't read |
| `live` (default) | Also menus or match, the match timer, the group's voice chat |
| `full` | Also your name, rank and last session, and a Career Profile button. Needs `tag` |
| `custom` | The card you chose with `card use`: one of the built-in cards, or one added from a share code |

`full` and `custom` look your public career profile up when the game opens and about twelve minutes after it
closes. Without a BattleTag, or with a private profile, they show what `live` shows plus what the program counted
itself (matches tonight, hours played).

If another Discord account than the first one seen is signed in, the profile is held back from its card.

Menus and matches come from voice-chat lines. With voice chat off, or before the menus are reached, the log can't
tell them apart, and the card then says "In a Match", as Recall's does.

## Where it looks for the game

The game is found in the process list as `Overwatch.exe` (also when Wine runs it). Its log is looked for in the
running game's own Wine prefix first, when the system tells it, then in these places. `ow-presence where` lists them
on your computer; `ow-presence log <file>` names the log yourself.

| System | Places | Tried with the real game |
| --- | --- | --- |
| macOS | Recall's data folder (also when moved), CrossOver's and Whisky's bottles, `~/.wine` and `WINEPREFIX` | Recall only |
| Windows | `Documents\Overwatch\Logs`, also under OneDrive | No |
| Linux | Steam's libraries (Proton), Lutris (`~/Games`), Bottles, Heroic, `~/.wine` and `WINEPREFIX` | No |

Everything else is covered by `cargo test` against written logs and a fake Discord, on the three systems in CI. On
Windows, finding the process, the log and Discord's named pipe compiles and is tested in parts, but nobody has run
it beside the game yet.

Played through Recall on a Mac, the card is the same as Recall's own, with its "Get Recall for Mac" button. Anywhere
else the card names no launcher.

## Privacy

Two things leave the program:

- **The card, to the Discord app on this computer**, over Discord's local socket. Discord shows it to whoever can
  see your activity. Pictures on a card (rank and hero icons, your avatar) are addresses: Discord loads them itself.
- **Your BattleTag, to OverFast** (`overfast-api.tekrop.fr`, an open-source reader of Blizzard's public career
  pages), and only when you set one with `tag`: as the player id `Name-1234`, or the name alone when that id isn't
  found. Nothing else is sent with it. Without a tag there is no network use at all, and a build with
  `--no-default-features` has no network code.

The game's log is read on this computer, for its voice-chat lines only (a channel joined or left, how many are in
it), and nothing of it is copied anywhere. Nothing is sent to the authors of this program: there is no telemetry and
no update check.

What `--verbose` and `status` print never includes your BattleTag, names or what a card shows.

## Files it keeps

| File | Folder | |
| --- | --- | --- |
| `settings.json` | config | Level, on or off, BattleTag, the cards, a chosen log |
| `career-history.json` | data | Sessions: when, how long, how many matches, rank changes |
| `career-profile.json` | data | What the last look-up learned of the profile |
| `ow-presence.lock` | data | Held while the program runs |

| System | config | data |
| --- | --- | --- |
| macOS | `~/Library/Application Support/ow-presence` | the same |
| Windows | `%APPDATA%\ow-presence` | the same |
| Linux | `$XDG_CONFIG_HOME/ow-presence` (`~/.config`) | `$XDG_DATA_HOME/ow-presence` (`~/.local/share`) |

A card's weeks start on the day the system's calendar starts them on a Mac, as in Recall, and on Monday on Windows
and Linux. To name the day yourself, put `"firstWeekday": "sunday"` (a weekday's English name) in `settings.json`;
no command sets it.

`--home <dir>` or `OW_PRESENCE_HOME` puts both in one folder. `export` writes one CSV file where you say, or into
Downloads. `erase --everything --yes` removes all of the above.

## Build

Needs a current stable Rust.

```sh
cargo build --release        # target/release/ow-presence
cargo test
cargo build --release --no-default-features   # without the network: no profile look-up
```

`src/app.rs` is the program (one loop on one thread), `src/presence.rs` decides the card, `src/cli.rs` is the
command line. The rest are the parts ported from Swift, each with its tests; comments starting `Swift:` mark where
they differ from the original.

## Not done yet

- No window, tray icon or start at login: it is a terminal program, and the settings are changed by command.
- No card editor: cards are chosen from the built-in ones or added by share code.
- Not tried with the real game on Windows and Linux, or with CrossOver and Whisky on a Mac.
- A Downloads folder moved elsewhere on Windows isn't followed (`export <file>` names the place).
- A change of the log's place or of the level takes effect at once; a change of the OverFast server or of the Discord
  application in the settings file needs a restart.

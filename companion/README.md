# ow-presence

A command-line prototype that shows Overwatch in Discord ("Playing Overwatch", in the menus or in a match, a timer,
and how many are in your group's voice chat) without the Recall app. It finds the running game, reads the voice-chat
lines of the game's own `Overwatch.log`, and talks to the Discord app on the same computer. It uses no account and no
network, and it never writes in the game's folders.

It is a port of the Basic and Live cards in Recall's `app/Sources/Discord/DiscordPresence.swift`.

## Build and run

```sh
cargo build --release
./target/release/ow-presence
```

Start it before or after the game; start Discord whenever you like. Ctrl-C takes the card down and quits.
If you play through Recall, turn its own Discord activity off first, or both show a card.

| Option | |
| --- | --- |
| `--level basic\|live` | `basic`: playing, and for how long. `live` (default): also menus or match, match timer, group voice |
| `--log <file>` | Use this `Overwatch.log` instead of looking for one |
| `--recall-root <dir>` | Recall's data folder, if you moved it from the default place |
| `--app-id <digits>` | The Discord application the card runs under (default: the Overwatch listing) |
| `--large-image`, `--small-image <url>` | Pictures (https), off by default; hover texts with `--large-text`, `--small-text` |
| `--dry-run` | Print each activity as JSON instead of telling Discord (`null`: the card is taken down) |
| `--verbose` | Log events and state changes to stderr |

If the card doesn't show, `--dry-run --verbose` tells whether the game and the log are found. Discord's
Settings › Activity Privacy must allow sharing your activity.

## What works

| | |
| --- | --- |
| Log parsing, match tracking, the cards, Discord's protocol | Covered by `cargo test`, against a synthetic log and a fake Discord, on Linux |
| macOS with Recall | Compiles. **Not yet tried** with the real game and Discord |
| Windows | Compiles. **Untested**: finding the process and log, and the named pipe |
| Linux (Steam/Proton, Lutris, Wine) | **Untested** with the real game: the log is looked for in the usual prefixes only |

Known limits:

- Menus and matches come from voice-chat lines. With voice chat off, in the group's voice, or before the menus are
  reached, the log can't tell them apart, and the card then says "In a Match", as Recall's does.
- The computer sleeping during a match isn't noticed (Recall ends the match then).
- Recall's data folder is only looked for in the default place; another needs `--recall-root`.
- Full and Custom cards (career profile, rank, buttons) are not here.

## What the activity used from Recall → what replaces it

| From Recall | Here |
| --- | --- |
| The game's process, from Recall's own Overwatch app and its watch on Wine | A scan of the process list for `Overwatch.exe`, every 3 seconds |
| When the game opened, and when it closed | The process's start time; the same scan |
| The data folder Recall is set up in | The default data folder, `--recall-root`, or the usual places on Windows and Linux; `--log` for anywhere else |
| macOS telling when the log changes | A look at the log every second |
| Settings › Discord (level, on or off) | `--level`, and running the program or not |
| The Mac badge | `--small-image`, off by default |

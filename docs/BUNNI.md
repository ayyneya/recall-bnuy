# Bunni

Bunni is neya's fork of [Recall](https://github.com/AsherJN/recall), the free app for playing Overwatch on Apple
Silicon. It is Recall with its own look (the bunny, icon and panels) and more Discord activity options. The game
engine, setup and performance work are Recall's, unchanged. Bunni follows each new Recall release, usually within a
day or two.

Bunni is not made, checked or supported by Recall's author. Problems with Bunni go to
[Bunni's issues](https://github.com/ayyneya/recall-bnuy/issues), not to Recall.

## Download

From [Bunni's releases](https://github.com/ayyneya/recall-bnuy/releases/latest): open `Recall-<version>.dmg` and
drag **Recall (Bunni)** into Applications. It installs beside official Recall, not over it.

The Homebrew commands in the [installation guide](INSTALLATION.md) install official Recall, not Bunni.

## Not signed by Apple

Recall is signed and notarized with an Apple Developer ID. Bunni is not: it is signed with neya's own certificate,
which macOS does not know. So the first time you open it, macOS refuses. Open **System Settings**, **Privacy &
Security**, scroll down to the message about Recall (Bunni), and click **Open Anyway**. You only do this once;
updates do not ask again.

You still never need to switch off Gatekeeper or any other macOS protection.

## How it updates

Bunni checks [its own releases](https://github.com/ayyneya/recall-bnuy/releases) on GitHub, the same way Recall
checks Recall's. When there is a new version you see the update prompt; nothing installs without you.

- **Usually a small patch.** Most updates are a download of a few MB instead of the full 251 MB. The app builds the
  new version beside the installed one, checks every file and the signature, and only then swaps it in. If anything
  does not match, it downloads the full version instead, in the same click. A patch can only save time.
- **Only neya's certificate is accepted.** An update signed by anyone else, Apple included, is refused.
- **Turning patches off.** In Terminal: `defaults write org.overwatch2mac.launcher.bunni bunniDeltaUpdates -bool NO`.
  Updates then always download the full version. `-bool YES` turns them back on.
- **What it sends.** The requests carry no account and no identifier. Like any web request they reach GitHub from
  your IP address. The name of the patch file asked for includes the version you have installed. Bunni also asks
  GitHub for Recall's latest version, to tell you when Recall is ahead.
- **When an update fails,** send the output of
  `defaults read org.overwatch2mac.launcher.bunni bunniLastUpdate` and **Save Logs** (Help menu) with your issue.

## Going back to Recall

Bunni and Recall share the game, Battle.net and its sign-in, so switching costs nothing but Bunni's own settings.
Quit Bunni, move **Recall (Bunni)** from Applications to the Bin, and install
[Recall](https://github.com/AsherJN/recall/releases/latest). Bunni copied Recall's settings once when you first
opened it; changes you made in Bunni do not go back.

If Bunni stops following Recall (the app says Recall is out and Bunni has not followed for a long time), go back to
Recall: it is the original, and it keeps working.

## Reporting a security problem

See [SECURITY.md](../SECURITY.md).

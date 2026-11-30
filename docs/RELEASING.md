# Releasing Bunni

How to put a new Bunni in players' hands. No assistant needed.

GitHub builds, signs and publishes. All you need is your change pushed to the `bnuy` branch, and `gh` signed in
on your Mac.

**Just merged this pipeline?** Do the [one-time setup](#one-time-setup) at the end of this page first, in its
order. Until then releases still sign with the repository-level certificate secrets, so nothing is broken, but
the certificate is less protected than it should be.

> **Never run `scripts/fork_certificate.sh` in any way this guide does not name.**
> The script can no longer make a certificate by accident, but `--new` and `--use-spare` on purpose lock players
> out of updates. Keep a copy of `~/.recalldiscord-certificate.p12` and its password (Keychain Access,
> "RecallDiscordCertificate") in two safe places that are not this Mac and not GitHub.

## Ship it

One command, from the repository folder:

    scripts/fork_ship.sh fix "Fixed the theme editor closing by itself"

It checks that everything is pushed and that the tests passed, shows you the plan, and asks you to type
`release`. Then it starts the build and waits. When it finishes it prints one line that says what was published.

Or with the menu, which does the same through `fork_ship.sh` and shows the run live (nicest in Ghostty):

    scripts/bunni.py           # arrow keys and Enter
    scripts/bunni.py --demo    # every screen with pretend commands: nothing reaches GitHub or players
    scripts/bunni.py --recall  # a design of the same menu for Recall itself, pretend only

**Release notes** in the menu opens a published release's lines in English, 中文 and 한국어 and lets you
change, add, remove or reorder them and set its heads-up line; you see what changes before typing `save`.
The same from the command line: `scripts/fork_ship.sh note v1.6.7-bunni.6 --line "…" --line "…" --zh-line "…"`.

Animations stop while the window is in the background; `BUNNI_CALM=1` turns them off altogether,
`BUNNI_IMAGES=0` leaves out the app icon, `--no-mouse` leaves the mouse to the terminal.

Or in a browser:

1. Open the repository on github.com and click **Actions**.
2. In the list on the left, click **Release Bunni**.
3. On the right, click **Run workflow**. Leave the branch on `bnuy`.
4. Pick a **Kind**. Type the **Note**. Leave the other boxes alone unless you mean them:
   - **Urgent**: see below.
   - **Prepare only**: publish it where players cannot see it yet (see "Try before players do").
   - **Practice run**: build everything, publish nothing.
5. Click the green **Run workflow** button.
6. Click the run that appears. The plan is at the top of its summary. The result is at the bottom.

How long a run takes (targets; the first practice runs will tell, and this table gets the real numbers):

| Run | Target |
|---|---|
| `fix`, `small`, `big` with a green push check | 20 minutes |
| Recall follow-up, clean merge | 35 minutes |
| Recall follow-up with repair | up to 90 minutes |

## Pick a kind

| Kind | Use it when | What players get |
|---|---|---|
| `fix` | something was broken and now works | a quiet update: a button in the footer, no pop-up |
| `small` | a few fixes or a small improvement | the update prompt once, with your line |
| `big` | a feature worth showing | the update prompt, then What's New |

Not sure? Pick `small`.

Three things to know about kinds:

- **Until players have the first new app (Phase 1B-a), every kind looks the same to them:** the update prompt,
  as today. The kind still matters to the pipeline, and it is recorded for later.
- **A `fix` is easy to miss.** Players only see a small button, so many will stay on the old version for days.
  (After a week the app asks once anyway. Much later, in Phase 3, fixes install by themselves at quit.) If
  everyone should get it soon, pick `small`. If players are hurt right now, tick Urgent.
- **Kinds stay honest by themselves.** If a player skipped a `big` release and your next release is a `fix`,
  that player is asked as for a big one. You do not have to think about it; the plan shows who it is quiet for.

Picked wrong? Nothing breaks. The job stops before publishing and tells you which kind fits. For example, a
`fix` may not change the game engine, and its update must be small. Run it again with the kind it names.

**Urgent** is a tick box, not a kind. Tick it only when players are hurt right now: a crash, or the game will not
start. Players on the new app then see the prompt every time they open it until they update. (Players on older
copies see the prompt for every release anyway.)

There is also a kind called `recall`. You rarely pick it: it means "follow Recall's newest release now". See
"When Recall releases".

## The one line

Write what a player would notice, in plain words. 8 to 120 characters. No Markdown, no @names.

- Good: `Fixed the theme editor closing by itself`
- Bad: `refactor ThemeStore` (players do not know what that is)
- Bad: `Small fixes` (says nothing)

Korean and Chinese players see the same line unless you add translations:

    scripts/fork_ship.sh fix "Fixed the theme editor closing by itself" --ko "..." --zh "..."

## What happens after you start it

1. **Plan** (seconds). The version, the kind, the commits it contains, which older versions get a small update,
   and who it is quiet for. Read it. This is the moment to stop if something looks wrong.
2. **Build and test.**
3. **Sign**, make the small updates, and test each one with the update code of the apps players actually have,
   both as a small update and as a full download.
4. **Publish**, then a last check of what installed apps will actually see.

Done looks like a green run whose summary ends with a line like:

    Published 1.6.7.6 (fix) · patch 0.5 MB from 1.6.7.5 · players see: "Fixed the theme editor closing by itself"

Version numbers pick themselves. `1.6.7-bunni.6` is shown to players as 1.6.7.6. The first Bunni on a new Recall
has no last number. Numbers can skip (a run that failed late used one up). That is normal and harmless.

## Check that it worked

    scripts/fork_ship.sh status

It shows the live release, anything prepared or pulled, and then, for every older version, what it would
download (a small update or the full 251 MB image) and the line the app shows in English, Chinese and Korean.
The download count It includes the build machine
and curious visitors, so read them as "something is moving", not as a number of players.

Then open Bunni on your own Mac and choose **Check for Updates**. You should see your line.

## Try before players do

A practice run that publishes nothing:

    scripts/fork_ship.sh try fix "Themes you can share"

It does everything except publish, including the checks for the kind you named. The files it built can be
downloaded from the run for one day. A practice build never updates itself, so do not install it over your real
app; it is for looking.

For anything you want to live with before players do, prepare it, try it, then let it out:

    scripts/fork_ship.sh big "Themes you can share" --prepare     # players see nothing yet
    scripts/fork_ship.sh promote                                  # after you updated your own Mac and played once

Getting a prepared release onto your own Mac:

- **Before your Mac runs the first new app (Phase 1B-a):** it cannot see prepared releases. Open the prepared
  release's page on github.com, download `Recall-<version>.dmg`, and drag the app over yours.
- **After that:** run this once, and your Mac is offered prepared releases like any update:

      defaults write org.overwatch2mac.launcher.bunni updatePrereleases -bool YES

To promote by hand in a browser: **Releases**, open the prepared one, pencil, untick **Set as a pre-release**,
tick **Set as the latest release**, **Update release**. Only do this for the newest release; making an older one
"latest" hides the newest from players. (The command refuses that. The website does not.)

## Small extras

These work now. Players see most of them only once they run the Phase 1B-a app; until then the
update prompt shows your line as always.

    scripts/fork_ship.sh fix "Fixed a crash" --heading "Hotfix"     # shown as "3 Dec · Hotfix" under "Since then"
    scripts/fork_ship.sh fix "Fixed a crash" --announce             # quiet update, but tells players once afterwards
    scripts/fork_ship.sh note "Better wording for the line"         # repair the note of the live release
    scripts/fork_ship.sh issue "Theme editor can close. Fix soon."  # known-issue line, no update
    scripts/fork_ship.sh issue --clear
    scripts/fork_ship.sh big "Themes you can share" --at "2026-12-05 18:00"   # goes live by itself, up to 30 min late
    scripts/fork_ship.sh unschedule

Fix lines pile up under the last small or big release's notes. The next small or big release starts a fresh list.

## When Recall releases

The hourly job notices. It opens an issue, "Recall X is out. Bunni follows after ...", so you get a notification.
It notes exactly what Recall published. Then it waits a day and publishes Bunni on top of the new Recall by
itself. **If you do nothing, it ships after that day without anyone having read Recall's changes.** If Recall
changes its release during the day, the day starts again.

- **You want it now:** `scripts/fork_ship.sh recall`
- **You want it to wait:** put the label `hold` on that issue. Remove the label when you are ready.
- **The merge needed repairs:** the job says so in the issue and publishes the result as *prepared*. Players do
  not get it yet. Update your own Mac, play one match, then run `scripts/fork_ship.sh promote`.
- **It failed:** you get an issue called "Release failed: ...". Nothing was published, and the job does not try
  again until you close that issue. Read the last line of the run, fix or ignore, close the issue to retry, or
  run `scripts/fork_ship.sh recall`.
- **Nothing happened at all:** while an issue is open the job adds a "still watching" comment once a day. If two
  days pass without one, GitHub has switched the schedule off (it does that after 60 quiet days). Go to
  **Actions**, **Release Bunni**, and click **Enable workflow**.

A Recall update usually changes the game engine. Those releases are the big download for everyone, and they have
**no automatic way back** if they are bad. The day of waiting, and trying it yourself first with `hold` and
`--prepare`, are what protect players here.

The hourly job ships `bnuy` as it is. Do not keep anything on `bnuy` that you would not ship tonight.

## When it goes wrong

**The run is red.** Read the last line of the summary. It says one of two things:

- *Nothing was published.* Installed apps are fine. Fix it and run again. If the run got as far as signing, it
  used up a version number; the next run takes the next one.
- *Published, but the last check failed.* The job has already pulled the release for you if a rule was broken,
  or left it out and told you to run `scripts/fork_ship.sh status` if GitHub was just slow.

**A bad release is out.** Pull first, think afterwards. It takes ten seconds and can be undone.

    scripts/fork_ship.sh pull

By hand, also from a phone:

1. **Releases**, open the release before the bad one, pencil (**Edit**), tick **Set as the latest release**,
   **Update release**.
2. Open the bad one, **Edit**, tick **Set as a pre-release**. Put `[pulled] ` at the front of its title.
   **Update release**.

Players who do not have the bad version stop being offered it. One caveat once Phases 2 and 3 exist: a Mac that
had already prepared the bad version in the background drops it the next time the app is opened or brought to the
front, and at the latest about two hours later. Players who already installed it keep it until you publish the
repair.

*The bad release was your own change:*

    git revert <the bad commit>
    git push
    scripts/fork_ship.sh fix --urgent "Fixed the crash when opening Settings"

*The bad release was a Recall update:* do **not** revert the merge. Going back to the old Recall would make the
repair look older than the bad version, and players on the bad version would never get it. Fix the problem on
top of the new Recall (or wait for Recall's own fix and run `scripts/fork_ship.sh recall`), push, then:

    scripts/fork_ship.sh fix --urgent "Fixed ..."

The hourly job will not publish that same Recall version again by itself after a pull.

Players on the bad version get the repair as a small update, not as a 251 MB download.

**You pulled the wrong one.** `scripts/fork_ship.sh promote <tag>` puts it back. It asks you to type `promote`.

**Only the small update is bad, the release itself is fine.** Edit the release page and add `patches=off`
inside the hidden `<!-- update: ... -->` line near the top. New apps then download the full image. Then publish a
`fix`. (Older copies, 1.6.7.5 and before, ignore that switch; they already fall back to the full image by
themselves when a small update fails.)

## A player reports a problem

1. Ask them for **Save Logs** (in the app's Help menu) and the version shown in About.
2. In the saved logs open `journal.jsonl` (new app only). Each line is one step of an update. Look at the last
   `failed` line: `code` says what happened, in words close to the message the player saw.
   - `fallback image`: the small update did not fit their copy and the full version was used. Fine once. If
     several players show it for the same release, add `patches=off` to that release and tell the engineer.
   - `fallback legacy`: the new full-download path failed and the old one took over. Tell the engineer; do not
     switch the old path off yet.
   - `update_swap_refused`: macOS blocked the replacement. They need to allow Bunni under System Settings,
     Privacy & Security, App Management.
   - `rollback`: the new version did not start on their Mac and the app went back by itself.
3. Several players with the same failure on the same release: `scripts/fork_ship.sh pull`, then repair.
4. Older copies have no journal. Ask for the output of:
   `defaults read org.overwatch2mac.launcher.bunni bunniLastUpdate`

## The certificate

Every update must be signed with the one certificate players' apps trust. This section is for the bad day.

- **Always:** two copies of the `.p12` and its password in safe places that are not this Mac and not GitHub.
- **After the one-time setup:** when its practice run is green, GitHub has what it needs, and you can delete
  `~/.recalldiscord-certificate.p12` from the Mac. (On the Mac, any program you run can read it.) Keep your two
  copies.
- **Make a spare** (recommended, once): `scripts/fork_certificate.sh --backup`. It makes a second certificate,
  uploads nothing, and prints a line for the engineer to put into the next app release. Store the spare in a
  third place, apart from the first. Only copies that installed a release made after that know the spare.
- **You lost your copies but GitHub still releases fine:** nothing is broken yet. Make the spare now and ship it.
  GitHub will not give the certificate back to you, so this is your last warning.
- **The certificate was stolen, or GitHub lost it too:** run `scripts/fork_certificate.sh --use-spare` and follow
  the two lines it prints. Players whose app knows the spare update normally (one full download). Everyone else
  must download Bunni again by hand; tell them in Discord and in the README. There is no way to cancel a stolen
  certificate for copies that already trust it.
- **No spare, and the certificate is gone:** every player reinstalls by hand. This is the case the copies exist
  to prevent.

## Never

- Never delete a release, a tag, or a file on a release. Players on a deleted build would never update again.
- Never replace a file on a release, and never create a release by hand on the website.
- Never run `scripts/fork_certificate.sh` in any way this guide does not name. A new certificate locks every
  player out of updates.
- Never rename the repository or your GitHub account, and never make the repository private. Installed apps look
  for updates at this exact address; someone else could later take the old name.
- Not more than one release a day unless it is urgent. Every release closes Battle.net for every player.
- If you edit a release page by hand, keep the three note sections and the `## From Recall ...` line under them,
  and do not add a second hidden `<!-- ... -->` line. Then run `scripts/fork_ship.sh status` to see that apps
  still read it.

## The checklist (for the wall)

1. Is `bnuy` what I want players to have tonight?
2. Kind and one line chosen. Has Recall released since my last one? (The plan tells you.)
3. Read the plan.
4. After the green run: `status` shows a small update for the previous version, and my line.
5. `big` only: update my own Mac through the app before `promote`.
6. Something off: `pull` first.

## One-time setup

Once, right after this pipeline is merged into `bnuy`, in this order. About fifteen minutes. Until it is done,
releases still work: they use the repository-level certificate secrets, as before.

**1. Make the protected place for the certificate.**
On github.com: **Settings**, **Environments**, **New environment**, name `signing`, **Configure environment**.
Under "Deployment branches and tags" choose **Selected branches and tags**, add `bnuy`, save.

**2. Copy the certificate into it.**
The file `~/.recalldiscord-certificate.p12` must be in its place (put your copy back if you moved it). Then, from
the repository folder:

    scripts/fork_certificate.sh --environment signing

This uploads the certificate you already have, and only if it is the exact one installed copies trust. It cannot
make a new one; if the file is missing or different it stops, says so, and uploads nothing.

**3. Check it, then remove the old copies.**
`scripts/fork_ship.sh try fix "Setup check"` must end green. Only then: **Settings**, **Secrets and variables**,
**Actions**, delete the two repository secrets `FORK_CERT_P12` and `FORK_CERT_PASSWORD` (the copies in the
`signing` environment stay). Now you may also delete the `.p12` from the Mac. Keep your two copies.

**4. Protect the branch and the tags.**
**Settings**, **Rules**, **Rulesets**, **New ruleset**, **New branch ruleset**. Name `bnuy`. Enforcement
**Active**. Target: include by pattern `bnuy`. Tick **Restrict deletions** and **Block force pushes**. Create.
Then **New tag ruleset**. Name `release tags`. Active. Target patterns `v*` and `engine-*`. Tick **Restrict
deletions** and **Restrict updates**. Create.

What changes for you: you can no longer amend or rebase commits that are already pushed to `bnuy` (you have done
that before). Fix a mistake with a new commit instead.

**5. Give workflows read-only access by default.**
**Settings**, **Actions**, **General**, "Workflow permissions": **Read repository contents and packages
permissions**. Save.

**6. Check again.** `scripts/fork_ship.sh try fix "Setup check"` must end green.

**Also:** **Settings**, **Code security**, switch on **Private vulnerability reporting**, so the link in
`SECURITY.md` works.

**7. Recall follow-ups.** They stay off until Recall's Apple team ID is written into `UPSTREAM_TEAM` near the top
of `.github/workflows/fork-release.yml` (it checks that Recall's engine really comes from Recall). On your Mac:

    codesign -dvv /Applications/Recall.app 2>&1 | grep TeamIdentifier

Then set the variable `FORK_RELEASES_LIVE` to `true` (**Settings**, **Secrets and variables**, **Actions**,
**Variables**) so the hourly job and timed releases run. With the team ID in but the variable not `true`,
nothing happens by itself and `scripts/fork_ship.sh recall` follows Recall by hand.

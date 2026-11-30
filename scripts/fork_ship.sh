#!/bin/bash
# The one command for Bunni releases (updates-v2 spec 10.7, D.3, D.5, D.6, D.7). Run from the repository, on bnuy.
#
#   scripts/fork_ship.sh fix|small|big "line" [--urgent] [--prepare] [--at "2026-12-05 18:00"] [--heading "text"]
#                                             [--announce] [--ko "..."] [--zh "..."]
#   scripts/fork_ship.sh recall ["line"]       follow Recall's latest release now
#   scripts/fork_ship.sh try <kind> "line"     a practice run: everything except publishing
#   scripts/fork_ship.sh plan [kind]           what a release would be, without starting one
#   scripts/fork_ship.sh promote [tag]         a prepared release goes live
#   scripts/fork_ship.sh pull [tag]            take a release back; the one before is offered again
#   scripts/fork_ship.sh unschedule [tag]      a timed release stays prepared, with no time
#   scripts/fork_ship.sh note [tag] "line" [--ko "..."] [--zh "..."]   change the line of a published release
#   scripts/fork_ship.sh note [tag] --line "..." --line "..." [--zh-line "..."] [--ko-line "..."]   all its lines
#   scripts/fork_ship.sh issue "text" | issue --clear                  a known-issue line on the live release
#   scripts/fork_ship.sh status
#
# Needs git and gh (signed in); python3 from Xcode's command-line tools for everything but pull. Holds no key and
# builds nothing: releases are built, signed and checked by the Release Bunni workflow on GitHub.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
repo=${FORK_REPO:-ayyneya/recall-bnuy}
workflow=fork-release.yml

say() { printf '%s\n' "$*"; }
stop() { printf '%s\n' "$*" >&2; exit 1; }
python() { python3 -I "$@"; }

verb=${1:-}
[ -n "$verb" ] || { sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
shift
urgent=false prepare=false announce=false at='' heading='' ko='' zh='' clear=false
words=() lines=() zh_lines=() ko_lines=()
while [ $# -gt 0 ]; do
    case $1 in
        --urgent) urgent=true; shift;;
        --prepare) prepare=true; shift;;
        --announce) announce=true; shift;;
        --clear) clear=true; shift;;
        --at) [ $# -ge 2 ] || stop "--at needs a time, like \"2026-12-05 18:00\"."; at=$2; shift 2;;
        --heading) [ $# -ge 2 ] || stop "--heading needs a text."; heading=$2; shift 2;;
        --ko) [ $# -ge 2 ] || stop "--ko needs a line."; ko=$2; shift 2;;
        --zh) [ $# -ge 2 ] || stop "--zh needs a line."; zh=$2; shift 2;;
        --line) [ $# -ge 2 ] || stop "--line needs a line."; lines+=("$2"); shift 2;;
        --zh-line) [ $# -ge 2 ] || stop "--zh-line needs a line."; zh_lines+=("$2"); shift 2;;
        --ko-line) [ $# -ge 2 ] || stop "--ko-line needs a line."; ko_lines+=("$2"); shift 2;;
        --*) stop "Unknown option $1.";;
        *) words+=("$1"); shift;;
    esac
done
word() { local i=$1; if [ ${#words[@]} -gt "$i" ]; then printf '%s' "${words[$i]}"; fi; }

# "2026-12-05 18:00" in this Mac's time zone, as UTC.
utc() {
    local seconds
    if seconds=$(date -j -f '%Y-%m-%d %H:%M' "$1" +%s 2>/dev/null); then date -u -r "$seconds" +%Y-%m-%dT%H:%M:%SZ
    elif seconds=$(date -d "$1" +%s 2>/dev/null); then date -u -d "@$seconds" +%Y-%m-%dT%H:%M:%SZ
    else stop "\"$1\" is not a time like \"2026-12-05 18:00\"."; fi
}

latest_tag() { gh release view --repo "$repo" --json tagName --jq .tagName; }

check_branch() {
    [ "$(git -C "$root" rev-parse --abbrev-ref HEAD)" = bnuy ] || stop "Switch to bnuy first (git switch bnuy)."
    [ -z "$(git -C "$root" status --porcelain)" ] || stop "There are uncommitted changes. Commit or stash them first."
    git -C "$root" fetch -q --tags origin bnuy
    [ "$(git -C "$root" rev-parse HEAD)" = "$(git -C "$root" rev-parse origin/bnuy)" ] \
        || stop "bnuy is not pushed (or GitHub has newer commits). Push or pull first."
}

wait_for_check() {
    local sha state
    sha=$(git -C "$root" rev-parse HEAD)
    for _ in $(seq 1 60); do
        state=$(gh run list --repo "$repo" --workflow fork-check.yml --commit "$sha" --json status,conclusion \
            --jq '.[0] | "\(.status) \(.conclusion)"' 2>/dev/null || true)
        case $state in
            "completed success") return 0;;
            "completed "*) stop "The push check failed for this commit: fix it before releasing.";;
            "") # No check runs for a commit that changes nothing in app, tests or scripts: nothing to wait for.
                [ -n "$(git -C "$root" diff --name-only HEAD~1 HEAD -- app tests scripts 2>/dev/null)" ] || return 0;;
        esac
        say "Waiting for the push check ($state)..."
        sleep 30
    done
    stop "The push check has not finished after 30 minutes."
}

local_plan() {
    local kind=$1 note=$2 dry=$3
    EVENT=workflow_dispatch KIND=$kind NOTE=$note NOTE_KO=$ko NOTE_ZH=$zh HEADING=$heading URGENT=$urgent \
        ANNOUNCE=$announce PREPARE=$prepare AT=$at DRY_RUN=$dry REPO=$repo TRUSTED_SHA=HEAD \
        python "$here/fork_plan.py" plan --output "${TMPDIR:-/tmp}/fork-ship-plan.json"
}

dispatch() {
    local kind=$1 note=$2 dry=$3 started id
    started=$(date -u +%Y-%m-%dT%H:%M:%SZ)
    gh workflow run "$workflow" --repo "$repo" --ref bnuy -f kind="$kind" -f note="$note" -f note_ko="$ko" \
        -f note_zh="$zh" -f heading="$heading" -f urgent="$urgent" -f announce="$announce" -f prepare="$prepare" \
        -f at="$at" -f dry_run="$dry"
    for _ in $(seq 1 12); do
        sleep 5
        id=$(gh run list --repo "$repo" --workflow "$workflow" --event workflow_dispatch --limit 10 \
            --json databaseId,createdAt,headSha \
            --jq "[.[] | select(.createdAt >= \"$started\" and .headSha == \"$(git -C "$root" rev-parse HEAD)\")][0].databaseId // empty")
        [ -z "$id" ] || break
    done
    [ -n "$id" ] || stop "The run started but could not be found. See https://github.com/$repo/actions"
    say "Following https://github.com/$repo/actions/runs/$id"
    if gh run watch "$id" --repo "$repo" --exit-status > /dev/null; then
        if [ "$dry" = true ]; then
            say "Practice run passed. The image and patches can be downloaded from the run page for one day."
        else
            gh release list --repo "$repo" --limit 1
        fi
    else
        stop "The run failed: https://github.com/$repo/actions/runs/$id"
    fi
}

release() {
    local kind=$1 note=$2 dry=$3 answer
    if [ -n "$at" ]; then at=$(utc "$at"); prepare=true; say "Goes live at $at (UTC)."; fi
    check_branch
    if [ "$kind" != recall ]; then
        local last
        last=$(latest_tag)
        [ "$(git -C "$root" rev-list --count "$last..HEAD" 2>/dev/null || echo 1)" != 0 ] \
            || stop "There are no commits since $last, the live release."
        wait_for_check
    fi
    local_plan "$kind" "$note" "$dry" || stop "Nothing was started."
    if [ "$dry" = true ]; then answer=try; else printf 'Type release to start it: '; read -r answer; fi
    [ "$answer" = release ] || [ "$answer" = try ] || stop "Not started."
    dispatch "$kind" "$note" "$dry"
}

# Change a release's page through the notes builder, check it, and put the old page back if the check fails.
edit_page() {
    local tag=$1; shift
    local old=${TMPDIR:-/tmp}/fork-ship-old.md new=${TMPDIR:-/tmp}/fork-ship-new.md
    gh release view "$tag" --repo "$repo" --json body --jq .body > "$old"
    python "$here/fork_notes.py" edit --body "$old" --output "$new" "$@" || stop "The page was not changed."
    gh release edit "$tag" --repo "$repo" --notes-file "$new" > /dev/null
    if ! python "$here/fork_doctor.py" --repo "$repo" --tag "$tag"; then
        gh release edit "$tag" --repo "$repo" --notes-file "$old" > /dev/null
        stop "The new page would not read right on installed copies, so the old one is back."
    fi
    say "Changed the page of $tag."
}

case $verb in
    fix|small|big)
        note=$(word 0); [ -n "$note" ] || stop "Give the line players read, like: $0 $verb \"Fixed the theme editor closing by itself\""
        release "$verb" "$note" false;;
    recall)
        release recall "$(word 0)" false;;
    try)
        kind=$(word 0) note=$(word 1)
        case $kind in fix|small|big|recall) ;; *) stop "Say which kind to practise: fix, small, big or recall.";; esac
        [ -n "$note" ] || [ "$kind" = recall ] || stop "Give the line players would read."
        release "$kind" "$note" true;;
    plan)
        kind=$(word 0); kind=${kind:-small}
        if [ -n "$at" ]; then at=$(utc "$at"); prepare=true; fi
        git -C "$root" fetch -q --tags origin bnuy || true
        note=$(word 1)
        [ -n "$note" ] || [ "$kind" = recall ] || note='The line players will read'
        local_plan "$kind" "$note" false || true;;
    promote)
        tag=$(word 0) extra=()
        if [ -n "$tag" ] && gh release view "$tag" --repo "$repo" --json name --jq .name | grep -q '^\[pulled\]'; then
            printf '%s was pulled. Type promote to make it live anyway: ' "$tag"; read -r answer
            [ "$answer" = promote ] || stop "Not promoted."
            extra=(--confirmed)
        fi
        tag=$(python "$here/fork_releases.py" --repo "$repo" promote-check ${tag:+"$tag"} ${extra[@]+"${extra[@]}"}) || exit 1
        git -C "$root" fetch -q --tags origin bnuy
        commit=$(git -C "$root" rev-list -n 1 "$tag")
        if ! git -C "$root" merge-base --is-ancestor "$commit" origin/bnuy; then
            git -C "$root" push -q origin "$commit:refs/heads/bnuy" \
                || stop "bnuy has new commits since this build. Run $0 recall to build a fresh follow-up on top of them."
        fi
        title=$(python "$here/fork_releases.py" --repo "$repo" title "$tag" --unpulled)
        gh release edit "$tag" --repo "$repo" --prerelease=false --latest --title "$title" > /dev/null
        if gh release view "$tag" --repo "$repo" --json body --jq .body | grep -q '<!-- promote-at:'; then
            edit_page "$tag" --clear-promote-at > /dev/null
        fi
        say "$tag is live.";;
    pull)
        if command -v python3 > /dev/null; then
            out=$(python "$here/fork_releases.py" --repo "$repo" pull-target ${words[0]+"${words[0]}"}) || stop "Nothing was pulled."
            read -r tag previous <<< "$out"
        else
            # Without python3: the given tag (or the latest) and the live release published before it.
            tag=${words[0]:-$(latest_tag)}
            previous=$(gh release list --repo "$repo" --limit 100 --exclude-drafts --exclude-pre-releases --json tagName \
                --jq "[.[].tagName] | (index(\"$tag\") // -1) as \$i | if \$i < 0 then empty else .[\$i + 1] end")
            [ -n "$previous" ] || stop "There is nothing to go back to."
        fi
        gh release edit "$previous" --repo "$repo" --latest > /dev/null
        title=$(gh release view "$tag" --repo "$repo" --json name --jq .name)
        case $title in "[pulled] "*) ;; *) title="[pulled] $title";; esac
        gh release edit "$tag" --repo "$repo" --prerelease --latest=false --title "$title" > /dev/null
        downloads=$(gh release view "$tag" --repo "$repo" --json assets --jq '[.assets[].downloadCount] | add // 0')
        say "Pulled $tag. Latest is $previous again. $downloads downloads so far."
        case $tag in
            *-bunni) say "The hourly job will not follow this Recall release again by itself. Repair on the new base (docs/RELEASING.md), then release.";;
        esac;;
    unschedule)
        tag=$(word 0)
        if [ -z "$tag" ]; then
            tag=$(python "$here/fork_releases.py" --repo "$repo" due --now 2999-01-01T00:00:00Z | head -1)
            [ -n "$tag" ] || stop "No release is waiting for a time."
        fi
        edit_page "$tag" --clear-promote-at
        say "$tag stays prepared, with no time. Promote it with: $0 promote $tag";;
    note)
        if [ ${#lines[@]} -gt 0 ] || [ ${#zh_lines[@]} -gt 0 ] || [ ${#ko_lines[@]} -gt 0 ]; then
            # Every line of the page at once (the menu's notes editor): --line for English, --zh-line, --ko-line.
            tag=$(word 0); tag=${tag:-$(latest_tag)}
            args=()
            for l in ${lines[@]+"${lines[@]}"}; do args+=(--note "$l"); done
            for l in ${zh_lines[@]+"${zh_lines[@]}"}; do args+=(--note-zh "$l"); done
            for l in ${ko_lines[@]+"${ko_lines[@]}"}; do args+=(--note-ko "$l"); done
            edit_page "$tag" "${args[@]}"
            exit 0
        fi
        if [ ${#words[@]} -ge 2 ]; then tag=${words[0]} line=${words[1]}; else tag=$(latest_tag) line=$(word 0); fi
        args=()
        [ -z "$line" ] || args+=(--note "$line")
        [ -z "$ko" ] || args+=(--note-ko "$ko")
        [ -z "$zh" ] || args+=(--note-zh "$zh")
        [ ${#args[@]} -gt 0 ] || stop "Give the new line, or --ko or --zh."
        edit_page "$tag" "${args[@]}";;
    issue)
        tag=$(latest_tag)
        if [ "$clear" = true ]; then edit_page "$tag" --clear-known-issue
        else
            text=$(word 0); [ -n "$text" ] || stop "Give the known issue in one line, or --clear."
            args=(--known-issue "$text")
            [ -z "$ko" ] || args+=(--known-issue-ko "$ko")
            [ -z "$zh" ] || args+=(--known-issue-zh "$zh")
            edit_page "$tag" "${args[@]}"
        fi;;
    status)
        python "$here/fork_releases.py" --repo "$repo" status
        say ''
        python "$here/fork_doctor.py" --repo "$repo";;
    *)
        stop "Unknown command $verb. Run $0 without arguments for the list.";;
esac

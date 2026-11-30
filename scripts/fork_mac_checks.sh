#!/bin/bash
# The checks only the owner's Mac can run (updates-v2 spec 15.4). Quit Bunni first: the single-instance lock is
# shared. It never touches the installed app: everything happens on scratch copies in a temporary folder.
#
#   scripts/fork_mac_checks.sh 1a IMAGE.dmg      a CI-signed image from a practice run (the run's "signed" download)
#
# Prints PASS, FAIL or BY HAND for each check and writes the whole output to ~/Desktop/bunni-mac-checks-<group>.txt
# to attach to an issue. A failed check is a result, not an emergency: each line says what happens instead.
set -uo pipefail
group=${1:-} image=${2:-}
requirement='identifier "org.overwatch2mac.launcher.bunni" and certificate leaf = H"26df528b7852fe567b835e08371499b7415d5dd9"'
image_requirement='identifier "org.overwatch2mac.launcher.bunni.image" and certificate leaf = H"26df528b7852fe567b835e08371499b7415d5dd9"'
report=$HOME/Desktop/bunni-mac-checks-$group.txt
scratch=$(mktemp -d)
point=$scratch/mount
# shellcheck disable=SC2329  # run by the trap
cleanup() { hdiutil detach "$point" -force >/dev/null 2>&1; rm -rf "$scratch"; }
trap cleanup EXIT
pass() { echo "PASS     $*"; }
fail() { echo "FAIL     $*"; }
hand() { echo "BY HAND  $*"; }

group_1a() {
    [ -f "$image" ] || { echo "Give the image from a practice run: $0 1a ~/Downloads/Recall-<version>.dmg"; return 2; }
    echo "Bunni Mac checks, group 1a, $(date), macOS $(sw_vers -productVersion)"
    echo "Image: $image"
    # M3: the signed image.
    if codesign --verify "-R=$image_requirement" "$image" 2>"$scratch/m3"; then pass "M3 the image is signed with the release certificate"
    else fail "M3 the image signature: $(cat "$scratch/m3"). If this stays: publish unsigned images (spec 5.1 fallback)."; fi
    mkdir "$point"
    if hdiutil attach -nobrowse -readonly -noautoopen -mountpoint "$point" "$image" >/dev/null 2>"$scratch/mount.log"; then
        pass "M3 the image mounts"
    else
        fail "M3 the image does not mount: $(cat "$scratch/mount.log")"; return 1
    fi
    # Kept after the script ends, for the one launch by hand; delete the folder afterwards.
    keep=$(mktemp -d "${TMPDIR:-/tmp}/bunni-mac-check.XXXXXX")
    app="$keep/Recall (Bunni).app"
    ditto "$point/Recall (Bunni).app" "$app"
    hdiutil detach "$point" -force >/dev/null 2>&1
    if codesign --verify --deep --strict "-R=$requirement" "$app" 2>"$scratch/pin"; then pass "M3 the app passes the leaf pin"
    else fail "M3 the app fails the leaf pin: $(cat "$scratch/pin")"; fi
    # M9: the stripped executable.
    signatures=$(codesign -dvvv "$app" 2>&1 | grep -c '^Authority=' || true)
    if [ "$signatures" = 1 ]; then pass "M9 one signature (codesign -dvvv shows one Authority line)"
    else fail "M9 codesign -dvvv shows $signatures Authority lines. If this stays: ship 1A without the strip step."; fi
    if nm "$app/Contents/MacOS/Recall" 2>/dev/null | grep -q ' t '; then fail "M9 local symbols are still in the executable"
    else pass "M9 the executable is stripped of local symbols"; fi
    # A downloaded image hands its quarantine flag to this copy, and Gatekeeper then stops the launch with its
    # "Not Opened" dialog. Players clear that once with Open Anyway; this scratch copy passed the leaf pin above.
    xattr -dr com.apple.quarantine "$app" 2>/dev/null || true
    "$app/Contents/MacOS/Recall" >"$scratch/launch.log" 2>&1 &
    pid=$!
    sleep 15
    if kill -0 "$pid" 2>/dev/null; then pass "M9 the stripped app runs for 15 seconds"
    else fail "M9 the stripped app quit within 15 seconds: $(tail -3 "$scratch/launch.log")"; fi
    before=$(find "$HOME/Library/Logs/DiagnosticReports" -maxdepth 1 -name '*Recall*' 2>/dev/null | wc -l | tr -d ' ')
    kill -SEGV "$pid" 2>/dev/null
    sleep 20
    after=$(find "$HOME/Library/Logs/DiagnosticReports" -maxdepth 1 -name '*Recall*' 2>/dev/null | wc -l | tr -d ' ')
    if [ "$after" -gt "$before" ]; then pass "M9 a forced crash leaves a report in ~/Library/Logs/DiagnosticReports"
    else fail "M9 a forced crash left no report. If this stays: ship 1A without the strip step."; fi
    hand "M9 open $app once by double-click and check that the window appears; then quit it"
    hand "M3 double-click $image in Finder: it opens like the old images"
    echo "M12 runs on GitHub's runner (the first Recall practice run), not here."
}

case $group in
    1a) group_1a 2>&1 | tee "$report"; status=${PIPESTATUS[0]};;
    *) echo "Usage: $0 1a IMAGE.dmg"; exit 2;;
esac
echo "Saved to $report"
exit "$status"

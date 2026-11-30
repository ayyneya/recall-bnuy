#!/bin/bash
# The installed copies' own update code, on the exact files to be published (updates-v2 spec 10.5, step 2).
#
#   scripts/fork_legacy_update.sh --image NEW.dmg --version V --patches DIR --bases DIR [--repo-root R]
#
# For every format-1 base in DIR/patches.json: a scratch copy of the base app (from its image in --bases) is updated
# by the harness built from that base's own tag (BunniUpdate.install, as installed copies run it), once with the
# patch and once with the full image. Both must print UPDATED, and both results must equal the new app and pass the
# leaf-pinned signature check. Exit 0 only if every base passes both ways. macOS only; runs nothing of the new app.
set -euo pipefail
root=$PWD image='' version='' patches='' bases=''
while [ $# -gt 0 ]; do
    case $1 in
        --image) image=$2; shift 2;;
        --version) version=$2; shift 2;;
        --patches) patches=$2; shift 2;;
        --bases) bases=$2; shift 2;;
        --repo-root) root=$2; shift 2;;
        *) echo "fork_legacy_update.sh: unknown argument $1" >&2; exit 2;;
    esac
done
[ -n "$image" ] && [ -n "$version" ] && [ -n "$patches" ] && [ -n "$bases" ] || { echo "usage: see the top of $0" >&2; exit 2; }
name='Recall (Bunni)' suite=org.overwatch2mac.launcher.bunni.delta-e2e reference=v1.6.7-bunni.5
requirement='=identifier "org.overwatch2mac.launcher.bunni" and certificate leaf = H"26df528b7852fe567b835e08371499b7415d5dd9"'
updater_files='app/Sources/Bunni/BunniDelta.swift app/Sources/Bunni/BunniUpdate.swift app/Sources/UpdateService.swift'
scratch=$(mktemp -d)
cleanup() {
    # mount() runs in a command substitution, so it notes its mount points in a file, not in a variable.
    if [ -f "$scratch/mounts" ]; then
        while IFS= read -r point; do hdiutil detach "$point" -force >/dev/null 2>&1 || true; done < "$scratch/mounts"
    fi
    for tree in "$scratch"/tree-*; do [ -d "$tree" ] && git -C "$root" worktree remove --force "$tree" >/dev/null 2>&1 || true; done
    defaults delete "$suite" >/dev/null 2>&1 || true
    rm -rf "$scratch" 2>/dev/null || echo "Legacy update test: could not remove $scratch" >&2
}
trap cleanup EXIT
fail() { echo "::error::Legacy update test: $*" >&2; exit 1; }
mount() {
    local point
    point=$(hdiutil attach -nobrowse -readonly -noautoopen -mountrandom "$scratch" -plist "$1" | plutil -extract system-entities xml1 -o - - \
        | grep -A1 '<key>mount-point</key>' | sed -n 's:.*<string>\(.*\)</string>.*:\1:p' | head -1)
    [ -n "$point" ] || fail "could not mount $1"
    echo "$point" >> "$scratch/mounts"
    echo "$point"
}
same() {
    python3 -I -c 'import sys; sys.path.append(sys.argv[3]); import fork_delta
d = fork_delta.same_tree(sys.argv[1], sys.argv[2]); print("\n".join(d[:20])); sys.exit(1 if d else 0)' "$1" "$2" "$root/scripts" \
        || fail "$3"
}

# The harness of a tag, built once per distinct updater: from the reference tag unless the base's own updater differs.
harness_for() {
    local tag=$1 use=$reference
    # shellcheck disable=SC2086
    if ! git -C "$root" diff --quiet "$reference" "$tag" -- $updater_files; then use=$tag; fi
    local binary=$scratch/harness-$use
    if [ ! -x "$binary" ]; then
        local tree=$scratch/tree-$use
        git -C "$root" worktree add --detach "$tree" "$use" >/dev/null 2>&1 || fail "tag $use is not in this checkout"
        (cd "$tree" && swiftc -O -target arm64-apple-macos26.5 -parse-as-library app/Sources/Localization.swift \
            app/Sources/Brand.swift app/Sources/SetupService.swift app/Sources/UpdateService.swift \
            app/Sources/Bunni/BunniDelta.swift app/Sources/Bunni/BunniUpdate.swift tests/BunniDeltaTests.swift \
            -o "$binary") >&2 || fail "the harness of $use does not build"
    fi
    echo "$binary"
}

new=$(mount "$image")/$name.app
[ -d "$new" ] || fail "$image holds no $name.app"
codesign --verify --deep --strict "-R$requirement" "$new" || fail "the new app fails the leaf-pinned signature check"
count=0
for line in $(python3 -I -c 'import json, sys
for b in json.load(open(sys.argv[1]))["bases"]:
    print(b["version"] + "|" + (b.get("image") or ""))' "$patches/patches.json"); do
    base=${line%%|*} file=${line#*|}
    [ -n "$file" ] && [ -f "$bases/$file" ] || fail "no image for base $base in $bases"
    harness=$(harness_for "v$base")
    old=$(mount "$bases/$file")/$name.app
    patch=$patches/Recall-$version.from-$base.delta1
    for how in patch image; do
        target=$scratch/$how-$base
        mkdir -p "$target"
        ditto "$old" "$target/$name.app"
        defaults delete "$suite" >/dev/null 2>&1 || true
        if [ $how = patch ]; then
            [ -f "$patch" ] || { echo "$base: no patch, so only the image path is tested"; continue; }
            use=$patch
        else
            use=-
        fi
        result=$("$harness" update "$target/$name.app" "$use" "$image" "$version") || fail "$base by $how: $result"
        # The harness prints BUILDING when the install starts, then its outcome on the last line.
        [[ ${result##*$'\n'} == UPDATED* ]] || fail "$base by $how: $result"
        if [ $how = patch ] && [[ $result != *"delta $base>$version ok"* ]]; then fail "$base: the patch was not used: $result"; fi
        same "$target/$name.app" "$new" "$base by $how: the updated app differs from the new one"
        codesign --verify --deep --strict "-R$requirement" "$target/$name.app" || fail "$base by $how: signature check"
        echo "$base by $how: UPDATED, equal to $version"
        count=$((count + 1))
    done
done
# The plan always keeps at least one older release as a base, so testing none means something upstream went wrong.
[ "$count" -gt 0 ] || fail "no installed version was tested (patches.json lists no bases)"
echo "Legacy update test: $count update(s), all equal to $version"

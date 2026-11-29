#!/bin/bash
# Update patches end to end on a Mac (docs/bunni-delta-updates-spec.md, 11.3): two real builds, signed with a throwaway
# certificate, a patch between them, and every route from the old app to the new one must give the published bytes.
# Run from the repository root with the engine where fork_release.py leaves it (runtime/runtime.tar.gz). Writes under
# runtime/delta-e2e/ and the temp folder only, never /Applications. About 10 minutes.
#   scripts/fork_delta_e2e.sh [FROM_REF=HEAD~1] [TO_REF=HEAD]
set -euo pipefail
from=${1:-HEAD~1} to=${2:-HEAD}
root=$(pwd)
[ -f runtime/runtime.tar.gz ] || { echo "runtime/runtime.tar.gz is missing: run fork_release.py once first.";exit 1;}
name='Recall (Bunni)' suite=org.overwatch2mac.launcher.bunni.delta-e2e old=9.9.1-bunni new=9.9.2-bunni
out=$root/runtime/delta-e2e temp=$(getconf DARWIN_USER_TEMP_DIR)
rm -rf "$out";mkdir -p "$out"
scratch=$(mktemp -d) keychain=$out/e2e.keychain-db point=
searched=()
while IFS= read -r line;do line=${line//\"/};searched+=("${line#"${line%%[![:space:]]*}"}");done < <(security list-keychains -d user)
cleanup() {
    set +e
    [ -n "$point" ] && hdiutil detach "$point" -force -quiet
    security list-keychains -d user -s "${searched[@]}"
    security delete-keychain "$keychain" 2>/dev/null
    for tree in "$scratch/wa" "$scratch/wb";do [ -d "$tree" ] && git -C "$root" worktree remove --force "$tree";done
    defaults delete $suite >/dev/null 2>&1
    rm -rf "$scratch" "$temp/bunni-delta-e2e"
}
trap cleanup EXIT
fail() { echo "FAIL: $*";exit 1;}
step() { echo;echo "== $*";}
same() {
    python3 -c 'import sys; sys.path.insert(0, "scripts"); import fork_delta
d = fork_delta.same_tree(sys.argv[1], sys.argv[2]); print("\n".join(d[:20])); sys.exit(1 if d else 0)' "$1" "$2" || fail "$3"
}
alone() { [ "$(ls -A "$1")" = "$name.app" ] || fail "left beside the app: $(ls -A "$1" | tr '\n' ' ')";}

step "1. throwaway signing identity"
lock=$(openssl rand -hex 16) password=$(openssl rand -hex 16)
cat > "$scratch/certificate.cnf" <<CNF
[req]
distinguished_name=name
x509_extensions=use
prompt=no
[name]
CN=BunniDeltaE2E
[use]
basicConstraints=critical,CA:false
keyUsage=critical,digitalSignature
extendedKeyUsage=critical,codeSigning
CNF
openssl req -x509 -newkey rsa:3072 -nodes -days 2 -keyout "$scratch/key" -out "$scratch/certificate" -config "$scratch/certificate.cnf" 2>/dev/null
legacy=$(openssl version | grep -q LibreSSL || echo -legacy)
openssl pkcs12 -export $legacy -inkey "$scratch/key" -in "$scratch/certificate" -out "$scratch/certificate.p12" -passout "pass:$password"
security create-keychain -p "$lock" "$keychain"
security set-keychain-settings "$keychain"
security unlock-keychain -p "$lock" "$keychain"
security list-keychains -d user -s "$keychain" "${searched[@]}"
security import "$scratch/certificate.p12" -k "$keychain" -P "$password" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$lock" "$keychain" >/dev/null
identity=$(security find-identity -p codesigning "$keychain" | awk '/BunniDeltaE2E/ {print $2; exit}')
[ -n "$identity" ] || fail "no identity"
sign=(codesign --force --timestamp=none --keychain "$keychain" --sign "$identity")

step "2. builds of $from ($old) and $to ($new)"
for side in a b;do
    ref=$([ $side = a ] && echo "$from" || echo "$to") version=$([ $side = a ] && echo $old || echo $new)
    git worktree add --detach "$scratch/w$side" "$ref" >/dev/null
    ln -s "$root/runtime" "$scratch/w$side/runtime"
    (cd "$scratch/w$side" && python3 scripts/fork_release.py --tag unused --version $version \
        --runtime-archive "$root/runtime/runtime.tar.gz" --output "$out/$side") > "$out/build-$side.log" 2>&1 \
        || fail "build of $ref: see $out/build-$side.log"
done
A=$out/a/$name.app B=$out/b/$name.app

step "3. engine change in B"
# The system Python, so the archive is written by the same zlib as the engine CI ships (Appendix C, probe 1).
/usr/bin/python3 - "$B/Contents/Resources/runtime.tar.gz" <<'PY'
import io, os, sys, tarfile
path = sys.argv[1]
edited = flipped = None
with tarfile.open(path) as old, tarfile.open(path + '.new', 'w:gz', compresslevel=3, format=old.format) as new:
    for member in old:
        data = old.extractfile(member) if member.isfile() else None
        if data and edited is None and 100 <= member.size <= 100000:
            body = data.read() + b'\n# changed by fork_delta_e2e.sh\n'
            member.size = len(body)
            data, edited = io.BytesIO(body), member.name
        elif data and flipped is None and member.size > 1 << 20:
            body = bytearray(data.read())
            for at in range(member.size // 2, member.size // 2 + 4096, 512):
                body[at] ^= 0xff
            data, flipped = io.BytesIO(bytes(body)), member.name
        new.addfile(member, data)
    added = tarfile.TarInfo('fork-delta-e2e.txt')
    body = b'added by fork_delta_e2e.sh\n'
    added.size, added.mode = len(body), 0o644
    new.addfile(added, io.BytesIO(body))
if not (edited and flipped):
    raise SystemExit('no member to edit')
os.replace(path + '.new', path)
print('edited', edited, 'flipped', flipped, 'added', added.name)
PY

step "4. sign and package"
for app in "$A" "$B";do
    for item in ow2-setup ow2-pipeline libpipeline_prepare.dylib pipeline-prepare pipeline-warm "Rosetta Check.app";do
        [ ! -e "$app/Contents/Helpers/$item" ] || "${sign[@]}" "$app/Contents/Helpers/$item"
    done
    "${sign[@]}" --entitlements "$(dirname "$app")/app.entitlements" "$app"
    codesign --verify --deep --strict "$app"
done
mkdir "$scratch/stage"
ditto "$B" "$scratch/stage/$name.app"
ln -s /Applications "$scratch/stage/Applications"
image=$out/Recall-$new.dmg
hdiutil create -quiet -volname "$name" -fs HFS+ -format UDZO -srcfolder "$scratch/stage" "$image"

step "5. make the patch"
point=$scratch/mount;mkdir "$point"
hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$point" "$image"
patch=$out/p.delta1
python3 scripts/fork_delta.py make --old "$A" --new "$point/$name.app" --output "$patch"
python3 scripts/fork_delta.py show "$patch" | python3 -c 'import json, sys
sys.exit(0 if any(e.get("gzip") for e in json.load(sys.stdin)["entries"]) else 1)' || fail "the patch has no gzip entry"
full=$scratch/full/$name.app
ditto "$point/$name.app" "$full"
hdiutil detach "$point" -force -quiet;point=

step "6. Python applier"
python3 scripts/fork_delta.py apply --base "$A" --patch "$patch" --output "$scratch/python.app"
same "$scratch/python.app" "$full" "the Python applier differs from the disk image"

step "7. Swift applier"
harness=$scratch/delta
swiftc -O -target arm64-apple-macos26.5 -parse-as-library app/Sources/Localization.swift app/Sources/Brand.swift \
    app/Sources/SetupService.swift app/Sources/UpdateService.swift app/Sources/Bunni/BunniDelta.swift \
    app/Sources/Bunni/BunniUpdate.swift tests/BunniDeltaTests.swift -o "$harness"
"$harness" apply "$A" "$patch" "$scratch/swift.app" >/dev/null
same "$scratch/swift.app" "$full" "the Swift applier differs from the disk image"
codesign --verify --deep --strict "$scratch/swift.app"

fresh() { rm -rf "$scratch/$1";mkdir -p "$scratch/$1";ditto "$A" "$scratch/$1/$name.app";defaults delete $suite >/dev/null 2>&1 || true;}
room=$temp/bunni-delta-e2e/update-delta

step "8. the whole updater"
fresh s8
began=$(date +%s)
result=$("$harness" update "$scratch/s8/$name.app" "$patch" "$image" $new) || fail "update: $result"
seconds=$(($(date +%s)-began))
echo "$result"
[[ $result == *"delta $old>$new ok"* ]] || fail "the patch was not used: $result"
same "$scratch/s8/$name.app" "$full" "the updated app differs from the disk image"
alone "$scratch/s8"
[ ! -e "$room" ] || fail "the patch room is left: $room"

step "9. every failure ends at the disk image's app"
python3 - "$patch" "$scratch/flipped.delta1" "$scratch/short.delta1" <<'PY'
import sys
data = bytearray(open(sys.argv[1], 'rb').read())
open(sys.argv[3], 'wb').write(data[:len(data) - 1000])
data[len(data) // 2] ^= 0x01
open(sys.argv[2], 'wb').write(data)
PY
executable=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$A/Contents/Info.plist")
resource=$(cd "$A" && find Contents/Resources -type f ! -name runtime.tar.gz ! -name Info.plist | sort | head -1)
for case in flipped short resource binary none;do
    fresh "s9-$case"
    app=$scratch/s9-$case/$name.app use=$patch
    case $case in
        flipped|short) use=$scratch/$case.delta1;;
        resource) printf x >> "$app/$resource";;
        binary) cp "$full/Contents/MacOS/$executable" "$app/Contents/MacOS/$executable";;
        none) use=-;;
    esac
    result=$("$harness" update "$app" "$use" "$image" $new) || fail "$case: $result"
    echo "$case: $result"
    [ $case = none ] || [[ $result == *" failed "*"full download"* ]] || fail "$case: the patch was not refused"
    same "$app" "$full" "$case: the app differs from the disk image"
    alone "$scratch/s9-$case"
done

step "10. cancel mid-build"
fresh s10
code=0;result=$("$harness" update "$scratch/s10/$name.app" "$patch" "$image" $new 40) || code=$?
[ $code = 3 ] || fail "cancel: exit $code, $result"
same "$scratch/s10/$name.app" "$A" "the cancelled update changed the app"
alone "$scratch/s10"

step "11. killed mid-build"
fresh s11
"$harness" update "$scratch/s11/$name.app" "$patch" "$image" $new > "$scratch/s11.log" 2>&1 & pid=$!
for _ in $(seq 600);do grep -q BUILDING "$scratch/s11.log" && break;sleep 0.1;done
grep -q BUILDING "$scratch/s11.log" || fail "the build never started: $(cat "$scratch/s11.log")"
kill -9 $pid 2>/dev/null || true;wait $pid 2>/dev/null || true
same "$scratch/s11/$name.app" "$A" "the killed update changed the app"
result=$("$harness" update "$scratch/s11/$name.app" "$patch" "$image" $new) || fail "after the kill: $result"
[[ $result == *delta_previous_attempt* ]] || fail "after the kill the patch was tried again: $result"
same "$scratch/s11/$name.app" "$full" "after the kill the app differs from the disk image"
alone "$scratch/s11"
[ ! -e "$room" ] || fail "the killed build's patch room is left: $room"

echo
echo "PASS: patch $(stat -f %z "$patch") bytes ($(stat -f %z "$image") for the disk image), update by patch in ${seconds}s"

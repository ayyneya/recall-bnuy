#!/bin/bash
# Everything bnuy (Bunni) must pass before a release. Run from the repository root.
set -euo pipefail
scratch=$(mktemp -d);trap 'rm -rf "$scratch"' EXIT
flags=(-O -target arm64-apple-macos26.5 -parse-as-library)
sources=$(find app/Sources -name '*.swift' ! -name Main.swift | sort)
# The app's sources once, as a library every test links (they were compiled again for each test: 27 minutes).
printf 'import AppKit\nfinal class AppDelegate: NSObject { @objc func forceQuit() {} }\n' > "$scratch/AppDelegateStub.swift"
# Whole-module on every core: about 1.5 minutes faster than file by file on the Mac.
swiftc "${flags[@]}" -wmo -num-threads "$(sysctl -n hw.ncpu)" -enable-testing -module-name RecallCore -emit-module -emit-module-path "$scratch/RecallCore.swiftmodule" \
    -emit-library -static $sources "$scratch/AppDelegateStub.swift" -o "$scratch/libRecallCore.a"
link=(-I "$scratch" -L "$scratch" -lRecallCore -Xlinker -all_load)
# A file as part of the app: the library's internals in reach, errors still naming the real file and line.
with_core() { { echo '@testable import RecallCore';echo "#sourceLocation(file: \"$PWD/$1\", line: 1)";cat "$1"; } > "$2"; }
# Main.swift still has to compile and link against everything else.
mkdir "$scratch/app";with_core app/Sources/Main.swift "$scratch/app/Main.swift"
swiftc "${flags[@]}" "${link[@]}" "$scratch/app/Main.swift" -o "$scratch/app/app"
for test in SupportReportTests HelpSearchTests LogBundleTests UpdateOfferTests MacOSShadersTests BunniThemeTests;do
    mkdir -p "$scratch/$test";with_core "tests/$test.swift" "$scratch/$test/$test.swift"
    # The support report test runs as a process named ow2-setup.
    binary=$scratch/$test/$([ $test = SupportReportTests ] && echo ow2-setup || echo run)
    swiftc "${flags[@]}" "${link[@]}" "$scratch/$test/$test.swift" -o "$binary"
    "$binary"
done
swiftc "${flags[@]}" app/Sources/Localization.swift app/Sources/Brand.swift app/Sources/SetupService.swift app/Sources/UpdateService.swift tests/UpdateServiceTests.swift -o "$scratch/update"
"$scratch/update"
swiftc "${flags[@]}" app/Sources/Localization.swift app/Sources/Brand.swift app/Sources/SetupService.swift app/Sources/UpdateService.swift app/Sources/Bunni/BunniDelta.swift app/Sources/Bunni/BunniUpdate.swift tests/BunniDeltaTests.swift -o "$scratch/delta"
"$scratch/delta"
BUNNI_DELTA_HARNESS="$scratch/delta" python3 tests/test_fork_delta.py
# The release pipeline's own scripts (updates-v2 spec 15.1); they also run on Linux in fork-check.yml.
for test in test_fork_notes test_fork_doctor test_fork_plan test_fork_release test_fork_patches test_fork_guard \
    test_fork_verify test_fork_releases test_fork_ship test_fork_certificate; do python3 -I "tests/$test.py"; done
python3 -I tests/update_trust_pins.py
python3 tests/test_discord.py
python3 tests/test_localization.py
python3 tests/run_advanced_settings.py

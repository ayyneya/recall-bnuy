#!/usr/bin/env python3
"""Pin test for the lines that decide what an installed copy accepts (updates-v2 spec 3.2 mechanism 2, 15.1).

    python3 -I tests/update_trust_pins.py [--root TREE]

Recall owns UpdateService.swift, AppModel.swift and Brand.swift and changes them, so the unattended merge may touch
them. This test fails unless the trust lines and the fork's hook in them are exactly what the spec states. The
release workflow's guard job runs this file from the trusted checkout against the merged tree. Phase 1A pins
today's lines; Phase 1B-a replaces them with the UpdateTrust delegations.
"""
import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]

# (file, exact text, how many times it must appear)
PINNED = [
    ('app/Sources/UpdateService.swift',
     'let text="identifier \\"\\(identifier)\\" and certificate leaf = H\\"\\(team)\\""', 1),
    ('app/Sources/UpdateService.swift',
     'return Insecure.SHA1.hash(data:SecCertificateCopyData(leaf) as Data).map { String(format:"%02x",$0) }.joined()', 1),
    ('app/Sources/UpdateService.swift',
     'let flags=SecCSFlags(rawValue:kSecCSCheckAllArchitectures|kSecCSStrictValidate|kSecCSCheckNestedCode)', 1),
    ('app/Sources/UpdateService.swift',
     'guard let suffix=version.range(of:"-(discord|bnuy|bunni)",options:.regularExpression) else { return version }', 1),
    ('app/Sources/AppModel.swift',
     'try await BunniUpdate.install(item,over:Bundle.main.bundleURL,team:team,identifier:identifier,work:work)', 1),
    ('app/Sources/Brand.swift', 'static let forkPath="ayyneya/recall-bnuy"', 1),
    ('app/Sources/Brand.swift',
     'static let releaseFeed=URL(string:"https://api.github.com/repos/\\(forkPath)/releases/latest")!', 1),
    ('app/Sources/Brand.swift', 'static func diskImage(_ version:String)->String { "\\(name)-\\(version).dmg" }', 1),
]
# Only in the files where the trust decision is made: these words would widen who may sign an update.
FORBIDDEN = [
    ('app/Sources/UpdateService.swift', r'anchor apple|notarized|kSecCSDefaultFlags\s*\)\s*==\s*errSecSuccess\s*\|\|'),
    ('app/Sources/Bunni/BunniUpdate.swift', r'anchor apple|notarized'),
]
ONE_CALL = [('app/Sources/UpdateService.swift', 'SecRequirementCreateWithString')]


def problems(root):
    found = []
    texts = {}

    def text(name):
        if name not in texts:
            path = Path(root)/name
            texts[name] = path.read_text() if path.exists() else None
        return texts[name]

    for name, line, count in PINNED:
        body = text(name)
        if body is None:
            found.append(f'{name} is missing')
            continue
        seen = body.count(line)
        if seen != count:
            found.append(f'{name}: expected {count} of `{line}`, found {seen}')
    for name, pattern in FORBIDDEN:
        body = text(name)
        if body is not None and re.search(pattern, body):
            found.append(f'{name}: contains {pattern!r}')
    for name, call in ONE_CALL:
        body = text(name) or ''
        if body.count(call) != 1:
            found.append(f'{name}: {call} must appear exactly once, found {body.count(call)}')
    return found


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--root', type=Path, default=ROOT)
    args = parser.parse_args(argv)
    found = problems(args.root)
    for line in found:
        print(f'update_trust_pins: {line}', file=sys.stderr)
    if not found:
        print('update_trust_pins: ok')
    return 1 if found else 0


if __name__ == '__main__':
    sys.exit(main())

#!/usr/bin/env python3
"""The guard between a merge and a build (updates-v2 spec 3.2, 10.3 job `guard`).

    fork_guard.py --trusted SHA --candidate SHA [--repo-root R]

Run from the trusted checkout. The candidate (a Recall merge, or the repair of one; the trusted commit itself for a
manual kind) is approved only if:

1. it descends from the trusted commit;
2. it changes none of the fork-owned files that decide what gets installed (the refuse list);
3. the pinned trust and hook lines in Recall-owned files are exactly as stated (tests/update_trust_pins.py of the
   trusted checkout, run against the candidate's files);
4. no file or folder in scripts/ or the repository root is named like a Python standard-library module, which
   `python3 -I` would not stop from being imported by a script in the same folder.

Prints what it refused; exit 0 only when approved. Standard library only; run as python3 -I.
"""
import argparse
import fnmatch
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
REFUSED = [
    '.github/*', 'scripts/fork_*', 'scripts/update_patch*',
    'app/Sources/UpdateTrust.swift', 'app/Sources/UpdateJournal.swift', 'app/Sources/UpdateInfo.swift',
    'app/Sources/UpdateCLI.swift', 'app/Sources/UpdateDownload.swift', 'app/Sources/UpdateSwap.swift',
    'app/Sources/UpdateImage.swift', 'app/Sources/UpdatePatch.swift', 'app/Sources/UpdatePatchInstaller.swift',
    'app/Sources/UpdateSchedule.swift', 'app/Sources/UpdateRollback.swift', 'app/Sources/EngineStore.swift',
    'app/Sources/Bunni/BunniDelta.swift', 'app/Sources/Bunni/BunniUpdate.swift', 'app/Sources/Bunni/BunniRelease.swift',
    'app/Sources/Bunni/BunniLegacy.swift',
    'tests/UpdatePatchTests.swift', 'tests/UpdateTrustTests.swift', 'tests/BunniDeltaTests.swift',
    'tests/test_update_patch.py', 'tests/test_fork_*', 'tests/update_patch_fuzz.py', 'tests/update_trust_pins.py',
    'tests/fixtures/fork/*',
]
PINNED_FILES = ['app/Sources/UpdateService.swift', 'app/Sources/AppModel.swift', 'app/Sources/Brand.swift',
                'app/Sources/Bunni/BunniUpdate.swift']


def git(root, *args, check=True):
    return subprocess.run(['git', '-C', str(root), *args], check=check, capture_output=True, text=True)


def refused(paths):
    return sorted(p for p in paths if any(fnmatch.fnmatchcase(p, pattern) for pattern in REFUSED))


def standard_names(names):
    # Python 3.10 and later list them; the Mac's own python3 is older, so a short list of the risky ones stands in.
    modules = set(getattr(sys, 'stdlib_module_names', ())) or {
        'abc', 'argparse', 'base64', 'collections', 'copy', 'datetime', 'enum', 'fnmatch', 'functools', 'glob',
        'hashlib', 'io', 'json', 'logging', 'os', 're', 'shutil', 'signal', 'socket', 'stat', 'string', 'struct',
        'subprocess', 'sys', 'tempfile', 'time', 'types', 'typing', 'zipfile', 'zlib', 'plistlib', 'pathlib'}
    out = []
    for name in names:
        stem = name[:-3] if name.endswith('.py') else name
        if '.' not in stem and stem in modules and stem != '__pycache__':
            out.append(name)
    return out


def check(root, trusted, candidate):
    found = []
    if git(root, 'merge-base', '--is-ancestor', trusted, candidate, check=False).returncode != 0:
        return [f'{candidate} does not descend from {trusted}']
    changed = git(root, 'diff', '--name-only', '--no-renames', trusted, candidate).stdout.split('\n')
    for path in refused([p for p in changed if p]):
        found.append(f'changes a protected file: {path}')
    with tempfile.TemporaryDirectory() as folder:
        for name in PINNED_FILES:
            shown = git(root, 'show', f'{candidate}:{name}', check=False)
            if shown.returncode == 0:
                (Path(folder)/name).parent.mkdir(parents=True, exist_ok=True)
                (Path(folder)/name).write_text(shown.stdout)
        sys.path.insert(0, str(Path(root)/'tests'))
        try:
            import update_trust_pins
        finally:
            sys.path.pop(0)
        found += [f'pin: {p}' for p in update_trust_pins.problems(folder)]
    for where in ('', 'scripts/'):
        names = git(root, 'ls-tree', '--name-only', f'{candidate}:{where}' if where else candidate).stdout.split('\n')
        for name in standard_names([n for n in names if n]):
            found.append(f'{where}{name} has the name of a Python standard-library module')
    return found


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--trusted', required=True)
    parser.add_argument('--candidate', required=True)
    parser.add_argument('--repo-root', type=Path, default=ROOT)
    args = parser.parse_args(argv)
    try:
        found = check(args.repo_root, args.trusted, args.candidate)
    except subprocess.CalledProcessError as error:
        print(f'fork_guard.py: {" ".join(error.cmd)} failed: {error.stderr.strip()}', file=sys.stderr)
        return 1
    for line in found:
        print(f'fork_guard.py: refused: {line}', file=sys.stderr)
    if not found:
        print(f'fork_guard.py: approved {args.candidate}')
    return 1 if found else 0


if __name__ == '__main__':
    sys.exit(main())

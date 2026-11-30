#!/usr/bin/env python3
"""Choose the bases of a release's update patches, fetch them, and make the patches (updates-v2 spec 9.2).

    fork_patches.py --image NEW.dmg --version V --facts facts.json --output DIR
                    [--repo R] [--cache DIR] [--leaf SHA1] [--releases-json FILE] [--tags-json FILE]

1. Every published release is a candidate, pre-releases included: a pulled release is marked pre-release and its
   players still need a patch for the repair. Drafts, practice builds and versions not below V are not.
2. What kind of base each one is comes from its tag's ledger (format, engine, leaf), without a download. Releases
   from before the ledger are in PRE_LEDGER.
3. A base signed with another certificate is dropped: its copies take the image.
4. Newest first: up to 6 with the new build's engine, then up to 2 others; then the always-included bases.
5. Each image comes from the cache folder by its SHA-256, or is downloaded and checked against GitHub's SHA-256.
6. Format 1 bases go to `fork_delta.py release --base-image ...` (frozen); format 2 arrives in Phase 1B-b.

Writes DIR/*.delta1 and DIR/patches.json (patches, skipped, bases). Standard library only; run as python3 -I.
"""
import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys

sys.path.append(str(Path(__file__).resolve().parent))
import fork_doctor as doctor  # noqa: E402
import fork_plan as plan_  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
LEAF = '26df528b7852fe567b835e08371499b7415d5dd9'
ENGINE_167 = '9965a4e814b24774ce57c82fb0f8b92d30545c7f94ef20e444ce2482fd4fda68'
# Releases tagged before the ledger existed (their tags carry no message). None: no patch code, never a base.
PRE_LEDGER = {
    '1.6.7-bunni': None, '1.6.7-bunni.2': None, '1.6.7-bunni.3': None,
    '1.6.7-bunni.4': {'format': 1, 'engine': ENGINE_167, 'leaf': LEAF},
    '1.6.7-bunni.5': {'format': 1, 'engine': ENGINE_167, 'leaf': LEAF},
    '1.6.7-bunni.6': {'format': 1, 'engine': ENGINE_167, 'leaf': LEAF},
}
SAME_ENGINE, OTHER_ENGINE = 6, 2
# The first releases with patch code, and the newest of format 1, always get a patch while this is set. Clear it
# (None) once the download counts of .delta1 assets have been zero for several releases.
ALWAYS_BASES_UNTIL = 'the owner clears it'
ALWAYS = ('1.6.7-bunni.4', '1.6.7-bunni.5')


def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as file:
        for chunk in iter(lambda: file.read(1 << 22), b''):
            digest.update(chunk)
    return digest.hexdigest()


def ledgers(tags):
    """{version: {format, engine, leaf} or None} from the tag messages, falling back to PRE_LEDGER."""
    out = {}
    for tag in tags:
        version = tag['name'][1:]
        fields = plan_.ledger_fields(tag.get('message'))
        if fields and fields.get('format'):
            try:
                out[version] = {'format': int(fields['format']), 'engine': fields.get('engine'),
                                'leaf': fields.get('leaf')}
            except ValueError:
                out[version] = None
        elif version in PRE_LEDGER:
            out[version] = PRE_LEDGER[version]
        else:
            out[version] = None
    for version, value in PRE_LEDGER.items():
        out.setdefault(version, value)
    return out


def choose(releases, kinds, version, engine, leaf=LEAF):
    """(chosen [(version, release)], skipped [(version, reason)]), newest first."""
    # A practice build (V-dry.N) never compares newer than anything, as installed copies see it; its bases are those
    # of the release it practises.
    version = re.sub(r'-dry\.\d+$', '', version)
    found = []
    for release in releases:
        if release.get('draft') or not (release.get('tag_name') or '').startswith('v'):
            continue
        base = doctor.tag_version(release)
        if not doctor.valid_release_version(base) or not doctor.newer(version, base):
            continue
        found.append((base, release))
    found.sort(key=lambda pair: doctor.parts(doctor.number(pair[0])) or [0], reverse=True)
    skipped, same, other = [], [], []
    for base, release in found:
        kind = kinds.get(base)
        if kind is None:
            skipped.append((base, 'no patch code in this version'))
        elif kind.get('format') != 1:
            skipped.append((base, f'format {kind.get("format")} is made from Phase 1B-b on'))
        elif kind.get('leaf') != leaf:
            skipped.append((base, 'signed with another certificate; its copies take the image'))
        else:
            group, limit = (same, SAME_ENGINE) if kind.get('engine') == engine else (other, OTHER_ENGINE)
            if len(group) < limit:
                group.append((base, release))
            else:
                skipped.append((base, f'more than {limit} bases with {"this" if group is same else "another"} engine'))
    chosen = same + other
    if ALWAYS_BASES_UNTIL:
        format1 = [pair for pair in found if (kinds.get(pair[0]) or {}).get('format') == 1
                   and (kinds.get(pair[0]) or {}).get('leaf') == leaf]
        always = [pair for pair in format1 if pair[0] in ALWAYS] + format1[:1]
        for pair in always:
            if pair[0] not in [c[0] for c in chosen]:
                chosen.append(pair)
                skipped = [s for s in skipped if s[0] != pair[0]]
    chosen.sort(key=lambda pair: doctor.parts(doctor.number(pair[0])) or [0], reverse=True)
    return chosen, skipped


def fetch(release, cache, work, repo):
    """The release's image, from the cache by SHA-256 or downloaded and checked. Returns the local path."""
    disk, why = doctor.image_of(dict(release, draft=False, prerelease=False))
    if disk is None:
        raise ValueError(why)
    digest = (disk.get('digest') or '').lower()
    expected = digest[7:] if digest.startswith('sha256:') else None
    if expected is None:
        raise ValueError('its image has no SHA-256 on GitHub')
    target = Path(work)/disk['name']
    cached = Path(cache)/f'{expected}.dmg' if cache else None
    if cached and cached.exists() and sha256(cached) == expected:
        shutil.copy2(cached, target)
        return target, expected
    subprocess.run(['gh', 'release', 'download', release['tag_name'], '--repo', repo, '--pattern', disk['name'],
                    '--dir', str(work), '--clobber'], check=True, capture_output=True)
    if sha256(target) != expected:
        raise ValueError('its image does not match its published SHA-256')
    if cached:
        cached.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(target, cached)
    return target, expected


def prune(cache, keep):
    """The cache keeps only this run's bases, so it does not grow without end."""
    if not cache or not Path(cache).exists():
        return
    for path in Path(cache).glob('*.dmg'):
        if path.stem not in keep:
            path.unlink()


def make(image, version, facts, output, repo, cache, leaf, releases, tags, generator=None):
    kinds = ledgers(tags)
    chosen, skipped = choose(releases, kinds, version, facts['engine_sha256'], leaf)
    output = Path(output)
    work = output.with_name(output.name + '.bases')
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    images, keep = [], set()
    for base, release in chosen:
        try:
            path, digest = fetch(release, cache, work, repo)
            images.append(path)
            keep.add(digest)
        except (ValueError, OSError, subprocess.CalledProcessError) as error:
            skipped.append((base, f'could not be fetched ({error})'))
    record = {'version': version, 'patches': [], 'skipped': [], 'bases': []}
    if images:
        command = [sys.executable, '-I', str(ROOT/'scripts/fork_delta.py'), 'release', '--image', str(image),
                   '--version', version, '--output', str(output)]
        for path in images:
            command += ['--base-image', str(path)]
        (generator or subprocess.run)(command, check=True)
        record = json.loads((output/'patches.json').read_text())
    else:
        output.mkdir(parents=True, exist_ok=True)
    record['skipped'] += [{'from': base, 'reason': reason} for base, reason in skipped]
    record['skipped'].sort(key=lambda s: doctor.parts(doctor.number(s['from'])) or [0], reverse=True)
    (output/'patches.json').write_text(json.dumps(record, indent=1) + '\n')
    prune(cache, keep)
    # The base images stay in DIR.bases for the legacy update test (fork_legacy_update.sh), which runs next.
    return record


def summary(record):
    lines = [f'{p["from"]}: {p["file"]}, {p["bytes"]:,} bytes' for p in record['patches']]
    lines += [f'{s["from"]}: no patch, {s["reason"]}' for s in record['skipped']]
    return lines


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--image', type=Path, required=True)
    parser.add_argument('--version', required=True)
    parser.add_argument('--facts', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--repo', default=os.environ.get('GITHUB_REPOSITORY') or doctor.REPO)
    parser.add_argument('--cache', type=Path)
    parser.add_argument('--leaf', default=LEAF)
    parser.add_argument('--releases-json', type=Path)
    parser.add_argument('--tags-json', type=Path, help='instead of reading the tags of this checkout')
    parser.add_argument('--repo-root', type=Path, default=ROOT)
    args = parser.parse_args(argv)
    try:
        releases = doctor.load_releases(args.repo, args.releases_json)
        if args.tags_json:
            tags = json.loads(args.tags_json.read_text())
        else:
            tags = plan_.GitHub(args.repo, '', args.repo_root, 'HEAD').tags()
        record = make(args.image, args.version, json.loads(args.facts.read_text()), args.output, args.repo,
                      args.cache, args.leaf, releases, tags)
    except doctor.NetworkError as error:
        print(f'fork_patches.py: GitHub could not be reached: {error}', file=sys.stderr)
        return 2
    except subprocess.CalledProcessError as error:
        print(f'fork_patches.py: {" ".join(map(str, error.cmd))} failed', file=sys.stderr)
        return 1
    lines = summary(record)
    for line in lines:
        print(line)
    report = os.environ.get('GITHUB_STEP_SUMMARY')
    if report:
        with open(report, 'a') as file:
            file.write('### Patch bases\n\n' + ''.join(f'- {line}\n' for line in lines))
    return 0


if __name__ == '__main__':
    sys.exit(main())

#!/usr/bin/env python3
"""What every installed copy of Bunni will see for a release (updates-v2 spec 9.3, section 12, 4.3 to 4.5).

    fork_doctor.py [--repo OWNER/NAME] [--tag vX] [--planned DIR] [--releases-json FILE] [--json]

For every published version it prints what that version is offered by the release (a patch and its size, or the
full image and why), the line it shows in English, Chinese and Korean, the kind v2 copies will see, and the minimum
macOS. Without --tag it checks the live latest release. --planned DIR checks a release that is not published yet:
DIR holds plan.json, publish.json and body.md, as the release job has them.

Exit 0: every rule holds. Exit 1: a rule is broken (the release would strand or confuse installed copies).
Exit 2: GitHub could not be reached, so nothing was decided.

The version, image and patch rules are line-for-line ports of the installed clients' code (app/Sources/
UpdateService.swift: UpdateCheck.parts, number, isNewer, minimumMacOS, parse; app/Sources/Bunni/BunniUpdate.swift:
offer). Standard library only; run as python3 -I.
"""
import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parent))
import fork_notes  # noqa: E402

REPO = 'ayyneya/recall-bnuy'
IMAGE_PREFIX = 'Recall'                      # Brand.diskImage: "\(name)-\(version).dmg"
PATCH_LIMIT = 512 << 20                      # BunniUpdate.limit
SUFFIX = re.compile(r'-(discord|bnuy|bunni)')
RELEASE_VERSION = re.compile(r'[0-9]+\.[0-9]+\.[0-9]+-bunni(\.[0-9]+)?')
HEX64 = re.compile(r'[0-9a-f]{64}')
SWIFT_INT = re.compile(r'[+-]?[0-9]+')
# Copies that have no patch code at all: they always take the full image (spec 4.1).
IMAGE_ONLY = ('1.6.7-bunni', '1.6.7-bunni.2', '1.6.7-bunni.3')
INT_MAX = (1 << 63) - 1


class NetworkError(Exception):
    """GitHub did not answer; nothing can be decided."""


# --- The installed clients' rules -------------------------------------------------------------------------------

def parts(value):
    """UpdateCheck.parts: 1 to 4 fields, each what Swift's Int(String) accepts and not negative; None otherwise."""
    fields = value.split('.')
    if not 1 <= len(fields) <= 4:
        return None
    numbers = []
    for field in fields:
        if not SWIFT_INT.fullmatch(field):
            return None
        number_ = int(field)
        if number_ < 0 or number_ > INT_MAX:
            return None
        numbers.append(number_)
    return numbers


def number(version):
    """UpdateCheck.number: '1.6.7-bunni.4' -> '1.6.7.4'; the one character after the suffix is dropped."""
    match = SUFFIX.search(version)
    if not match:
        return version
    fix = version[match.end():][1:]
    return version[:match.start()] + '.' + (fix or '0')


def is_newer(candidate, current):
    """UpdateCheck.isNewer on raw dotted numbers."""
    a, b = parts(candidate), parts(current)
    if a is None or b is None:
        return False
    for i in range(max(len(a), len(b))):
        x = a[i] if i < len(a) else 0
        y = b[i] if i < len(b) else 0
        if x != y:
            return x > y
    return False


def newer(version, installed):
    """What UpdateCheck.parse asks: is the release's version newer than the installed one."""
    return is_newer(number(version), number(installed))


def valid_release_version(version):
    return bool(RELEASE_VERSION.fullmatch(version)) and parts(number(version)) is not None


def runs(minimum, system):
    return parts(minimum) is not None and parts(system) is not None and not is_newer(minimum, system)


def tag_version(release):
    tag = release.get('tag_name') or ''
    return tag[1:] if tag.startswith('v') else tag


def dialect(version):
    """Which update code an installed version has: 'image' (no patch code) or 'delta1'. From Phase 1B-b on a third
    group reads patch2; until then every release from 1.6.7-bunni.4 on is a delta1 client."""
    return 'image' if version in IMAGE_ONLY else 'delta1'


def image_of(release):
    """UpdateCheck.parse's choice of disk image, or (None, why)."""
    version = tag_version(release)
    assets = release.get('assets') or []
    images = [a for a in assets if (a.get('name') or '').endswith(f'-{version}.dmg')]
    disk = next((a for a in images if a.get('name') == f'{IMAGE_PREFIX}-{version}.dmg'), None)
    if disk is None and len(images) == 1:
        disk = images[0]
    if disk is None:
        return None, f'update_unavailable: {len(images)} image(s) end in -{version}.dmg'
    url, size = disk.get('browser_download_url') or '', disk.get('size')
    if not url.startswith('https:') or not isinstance(size, int) or size <= 0:
        return None, 'update_unavailable: the image has no https link or no size'
    digest = (disk.get('digest') or '')
    has_digest = digest.startswith('sha256:') and HEX64.fullmatch(digest[7:].lower())
    has_checksum = any(a.get('name') == disk['name'] + '.sha256' for a in assets)
    if not has_digest and not has_checksum:
        return None, 'update_unavailable: no sha256 digest and no .sha256 file'
    return disk, ''


def image_offer(release, installed, system='26.5'):
    """UpdateCheck.parse for one installed version: (offered, why)."""
    if release.get('draft') or release.get('prerelease'):
        return False, 'draft or pre-release: never offered'
    version = tag_version(release)
    if not newer(version, installed):
        return False, 'not newer'
    minimum = fork_notes.client_minimum_macos(release.get('body') or '')
    if not runs(minimum, system):
        return False, f'needs macOS {minimum}'
    disk, why = image_of(release)
    if disk is None:
        return False, why
    return True, ''


def patch_offer(release, installed, full_size):
    """BunniUpdate.offer for an installed version: the .delta1 asset, or None."""
    if release.get('draft') or release.get('prerelease'):
        return None
    to = tag_version(release)
    if release.get('tag_name') not in ('v' + to, to):
        return None
    suffix = f'-{to}.from-{installed}.delta1'
    matches = [a for a in release.get('assets') or [] if (a.get('name') or '').endswith(suffix)]
    if len(matches) != 1:
        return None
    asset = matches[0]
    if asset.get('state') is not None and asset.get('state') != 'uploaded':
        return None
    size = asset.get('size')
    url = asset.get('browser_download_url') or ''
    if not url.startswith('https:') or not isinstance(size, int) or not 0 < size <= full_size // 2 or size > PATCH_LIMIT:
        return None
    digest = asset.get('digest') or ''
    if not digest.startswith('sha256:') or not HEX64.fullmatch(digest[7:].lower()):
        return None
    return asset


def offer(release, installed, system='26.5'):
    """What `installed` is offered by `release`, as if the release were the one /releases/latest serves."""
    shown = dict(release, draft=False, prerelease=False)
    ok, why = image_offer(shown, installed, system)
    if not ok:
        return {'offered': False, 'via': None, 'patch': None, 'bytes': 0, 'why': why}
    disk, _ = image_of(shown)
    patch = patch_offer(shown, installed, disk['size']) if dialect(installed) == 'delta1' else None
    if patch:
        return {'offered': True, 'via': 'patch', 'patch': patch['name'], 'bytes': patch['size'], 'why': ''}
    why = 'no patch code in this version' if dialect(installed) == 'image' else 'no patch from this version'
    return {'offered': True, 'via': 'image', 'patch': None, 'bytes': disk['size'], 'why': why}


def effective_kind(page, installed):
    """Spec 4.4 from the page's update line (kind, urgent, quiet-since, urgent-below): what a v2 copy on `installed`
    treats this release as before it has the signed keys. Unknown or missing: big."""
    kind = page.get('kind')
    if kind not in ('fix', 'small', 'big', 'recall'):
        kind = 'big'
    quiet = page.get('quiet_since') or page.get('quiet-since')
    if kind in ('fix', 'small') and (not quiet or newer(quiet, installed)):
        kind = 'big'
    urgent = page.get('urgent') in (True, '1', 1)
    below = page.get('urgent_below') or page.get('urgent-below')
    if below and below != '-' and newer(below, installed):
        urgent = True
    return kind, urgent


# --- GitHub -----------------------------------------------------------------------------------------------------

def gh_json(path, *, paginate=False):
    """A read through the gh tool. Raises NetworkError on any failure."""
    command = ['gh', 'api', '-H', 'Accept: application/vnd.github+json', path]
    if paginate:
        command[2:2] = ['--paginate', '--jq', '.[]']
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise NetworkError(str(error)) from error
    if result.returncode != 0:
        raise NetworkError(result.stderr.strip() or f'gh api {path} failed')
    try:
        if paginate:
            return [json.loads(line) for line in result.stdout.splitlines() if line.strip()]
        return json.loads(result.stdout)
    except json.JSONDecodeError as error:
        raise NetworkError(f'gh api {path}: {error}') from error


def load_releases(repo=REPO, fixture=None):
    """Every release that is not a draft, newest first, as GitHub's JSON."""
    releases = json.loads(Path(fixture).read_text()) if fixture else gh_json(f'repos/{repo}/releases?per_page=100', paginate=True)
    return [r for r in releases if not r.get('draft')]


def live_latest(releases):
    """The newest live release. GitHub's own 'latest' marker is not in the list, so the doctor also asks for it."""
    live = [r for r in releases if not r.get('prerelease')]
    return live[0] if live else None


# --- Rules ------------------------------------------------------------------------------------------------------

def check_release(release, others, *, expected_note=None, practice=False):
    """(problems, warnings) for `release` if it were the latest. `others`: every other published release."""
    problems, warnings = [], []
    version = tag_version(release)
    body = release.get('body') or ''
    if not practice:
        if not release.get('tag_name', '').startswith('v') or not valid_release_version(version):
            problems.append(f'L2: {version!r} is not a version installed copies can compare '
                            '(it must look like 1.6.7-bunni.7 or 1.6.8-bunni)')
        for other in others:
            if not other.get('prerelease') and not newer(version, tag_version(other)):
                problems.append(f'L2: {version} is not newer than the live release {tag_version(other)} for installed copies')
    disk, why = image_of(dict(release, draft=False, prerelease=False))
    if disk is None:
        problems.append(f'L3: {why}')
    else:
        stray = [a['name'] for a in release.get('assets') or [] if a['name'].endswith('.dmg') and a is not disk]
        if stray:
            problems.append(f'L3: other assets end in .dmg: {", ".join(stray)}')
        if disk.get('name') != f'{IMAGE_PREFIX}-{version}.dmg':
            problems.append(f'L3: the image is named {disk.get("name")}, not {IMAGE_PREFIX}-{version}.dmg')
    published = {tag_version(r) for r in others}
    seen = set()
    for asset in release.get('assets') or []:
        name = asset.get('name') or ''
        if not name.endswith('.delta1'):
            continue
        match = re.fullmatch(re.escape(f'{IMAGE_PREFIX}-{version}.from-') + r'(.+)\.delta1', name)
        if not match:
            problems.append(f'L5: {name} is not named {IMAGE_PREFIX}-{version}.from-<version>.delta1')
            continue
        base = match.group(1)
        if base in seen:
            problems.append(f'L5: two patches from {base}')
        seen.add(base)
        if base not in published:
            warnings.append(f'{name}: {base} is not a published release')
        if disk is not None and patch_offer(dict(release, draft=False, prerelease=False), base, disk['size']) is None:
            problems.append(f'L5: {name} would not be offered (size, digest, link or state)')
    page = fork_notes.parse(body)
    if page['legacy']:
        warnings.append('the page is from before the new pipeline: no update line, and Chinese and Korean copies may '
                        'show Recall\'s lines')
        for language, client in (('zh', 'zh-Hans'), ('ko', 'ko')):
            if not page['note'][language]:
                warnings.append(f'{client} copies show Recall\'s line, not the fork\'s')
    else:
        expected = None
        if expected_note:
            lines = {k: v if isinstance(v, list) else [v] for k, v in expected_note.items() if v}
            expected = {'note': {k: lines.get(k) or lines['en'] for k in ('en', 'zh', 'ko')}}
        problems += [f'page: {p}' for p in fork_notes.problems(body, expected)]
    return problems, warnings


def report(release, releases, *, system='26.5', practice=False, expected_note=None):
    """The full answer for one release: rules, and what each published version is offered."""
    others = [r for r in releases if r.get('tag_name') != release.get('tag_name')]
    problems, warnings = check_release(release, others, expected_note=expected_note, practice=practice)
    page = fork_notes.parse(release.get('body') or '')
    body = release.get('body') or ''
    versions = []
    for other in others:
        installed = tag_version(other)
        what = offer(release, installed, system)
        kind, urgent = effective_kind(page, installed)
        what.update(installed=installed, kind=kind, urgent=urgent)
        versions.append(what)
        if practice and what['offered']:
            problems.append(f'practice: {installed} would be offered this practice build')
    return {
        'tag': release.get('tag_name'), 'version': tag_version(release),
        'prerelease': bool(release.get('prerelease')),
        'minimum_macos': fork_notes.client_minimum_macos(body),
        'notes': {lang: fork_notes.client_notes(body, lang) for lang in ('en', 'zh-Hans', 'ko')},
        'versions': versions, 'problems': problems, 'warnings': warnings,
    }


def planned_release(folder, repo=REPO):
    """The release as GitHub will serve it, from the release job's plan.json, publish.json and body.md."""
    folder = Path(folder)
    plan = json.loads((folder/'plan.json').read_text())
    publish = json.loads((folder/'publish.json').read_text())
    tag = plan['tag'] if plan.get('dry_run') else 'v' + plan['version']
    assets = [{'name': f['name'], 'size': f['bytes'], 'digest': 'sha256:' + f['sha256'], 'state': 'uploaded',
               'browser_download_url': f'https://github.com/{repo}/releases/download/{tag}/{f["name"]}'}
              for f in publish['files']]
    release = {'tag_name': 'v' + plan['version'], 'name': '', 'draft': False, 'prerelease': False,
               'body': (folder/'body.md').read_text(), 'assets': assets}
    return release, plan


def print_report(result, out=print):
    out(f'{result["tag"]}{" (pre-release)" if result["prerelease"] else ""}: minimum macOS {result["minimum_macos"]}')
    for language, lines in result['notes'].items():
        out(f'  {language:<8} {lines}')
    for v in result['versions']:
        if v['offered']:
            how = f'patch {v["bytes"]:,} bytes' if v['via'] == 'patch' else f'full image {v["bytes"]:,} bytes ({v["why"]})'
            out(f'  on {v["installed"]:<16} -> {how}; v2 copies see it as {v["kind"]}{", urgent" if v["urgent"] else ""}')
        else:
            out(f'  on {v["installed"]:<16} -> nothing ({v["why"]})')
    for line in result['warnings']:
        out(f'  warning: {line}')
    for line in result['problems']:
        out(f'  BROKEN: {line}')
    out('  ok' if not result['problems'] else f'  {len(result["problems"])} rule(s) broken')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--repo', default=os.environ.get('GITHUB_REPOSITORY') or REPO)
    parser.add_argument('--tag', help='a published release (default: the live latest)')
    parser.add_argument('--planned', type=Path, help='a folder with plan.json, publish.json and body.md')
    parser.add_argument('--releases-json', type=Path, help='use this release list instead of asking GitHub')
    parser.add_argument('--macos', default='26.5', help='the macOS of the Mac to imagine (default 26.5)')
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args(argv)
    try:
        releases = load_releases(args.repo, args.releases_json)
        if args.planned:
            release, plan = planned_release(args.planned, args.repo)
            others = [r for r in releases if r.get('tag_name') != release['tag_name']]
            result = report(release, others, system=args.macos, practice=bool(plan.get('dry_run')),
                            expected_note=plan.get('note'))
        else:
            if args.tag:
                matches = [r for r in releases if r.get('tag_name') == args.tag]
                if not matches:
                    # Exit 2, as for no answer: right after publishing, GitHub's list may not show it yet.
                    print(f'fork_doctor.py: no published release {args.tag} (yet)', file=sys.stderr)
                    return 2
                release = matches[0]
            else:
                release = live_latest(releases)
                if release is None:
                    print('fork_doctor.py: no live release', file=sys.stderr)
                    return 1
                if not args.releases_json:
                    served = gh_json(f'repos/{args.repo}/releases/latest')
                    if served.get('tag_name') != release.get('tag_name'):
                        release = next((r for r in releases if r.get('tag_name') == served.get('tag_name')), served)
            result = report(release, releases, system=args.macos)
            if not args.tag and release.get('prerelease'):
                result['problems'].append('L1: releases/latest is a pre-release')
    except NetworkError as error:
        print(f'fork_doctor.py: GitHub could not be reached: {error}', file=sys.stderr)
        return 2
    except (OSError, KeyError, ValueError) as error:
        print(f'fork_doctor.py: {error}', file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=1))
    else:
        print_report(result)
    return 1 if result['problems'] else 0


if __name__ == '__main__':
    sys.exit(main())

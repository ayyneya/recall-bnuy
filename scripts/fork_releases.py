#!/usr/bin/env python3
"""Which release to promote, pull or publish at its time (updates-v2 spec 10.7, D.7). Shared by fork_ship.sh,
fork-promote.yml and the release job, so the rules live in one place.

    fork_releases.py promote-check [TAG]      prints the tag to promote, or one sentence and exit 1
    fork_releases.py pull-target [TAG]        prints "<tag to pull> <live tag that becomes latest again>"
    fork_releases.py due --now ISO            prints the prepared releases whose promote-at has passed
    fork_releases.py title TAG [--pulled|--unpulled]   prints the release's title with or without "[pulled] "
    fork_releases.py status                   a summary for the owner (the doctor on the latest, prepared, pulled)

Common options: --repo R, --releases-json FILE (tests). Reads only; the callers change the releases.
"""
import argparse
import datetime as dt
import json
from pathlib import Path
import sys

sys.path.append(str(Path(__file__).resolve().parent))
import fork_doctor as doctor  # noqa: E402
import fork_notes as notes  # noqa: E402

PULLED = '[pulled] '


class Refusal(Exception):
    """One sentence for the owner."""


def pulled(release):
    return (release.get('name') or '').startswith(PULLED.strip())


def live(releases):
    return [r for r in releases if not r.get('draft') and not r.get('prerelease')]


def highest(releases):
    best = None
    for release in releases:
        if best is None or doctor.newer(doctor.tag_version(release), doctor.tag_version(best)):
            best = release
    return best


def find(releases, tag):
    for release in releases:
        if release.get('tag_name') == tag:
            return release
    raise Refusal(f'There is no published release {tag}.')


def promote_check(releases, tag=None, confirmed=False):
    latest = highest(live(releases))
    if tag is None:
        waiting = [r for r in releases if r.get('prerelease') and not r.get('draft') and not pulled(r)
                   and (latest is None or doctor.newer(doctor.tag_version(r), doctor.tag_version(latest)))]
        if len(waiting) != 1:
            names = ', '.join(r['tag_name'] for r in waiting) or 'none'
            raise Refusal(f'Name the release to promote: the prepared releases newer than the live one are {names}.')
        release = waiting[0]
    else:
        release = find(releases, tag)
    if not release.get('prerelease'):
        raise Refusal(f'{release["tag_name"]} is already live.')
    if pulled(release) and not confirmed:
        raise Refusal(f'{release["tag_name"]} was pulled. Promote it only by naming it and typing the word promote.')
    if latest is not None and not doctor.newer(doctor.tag_version(release), doctor.tag_version(latest)):
        raise Refusal(f'{release["tag_name"]} is not newer than the live {latest["tag_name"]}, so installed copies '
                      'would stop being offered the newest release.')
    others = [r for r in releases if r is not release]
    problems, _ = doctor.check_release(release, others)
    if problems:
        raise Refusal(f'{release["tag_name"]} would not read right on installed copies: {problems[0]}')
    return release


def pull_target(releases, tag=None):
    latest = highest(live(releases))
    release = find(releases, tag) if tag else latest
    if release is None:
        raise Refusal('There is no live release to pull.')
    below = [r for r in live(releases) if r is not release
             and doctor.newer(doctor.tag_version(release), doctor.tag_version(r))]
    previous = highest(below)
    if previous is None:
        raise Refusal('There is nothing to go back to.')
    return release, previous


def due(releases, moment):
    out = []
    for release in releases:
        if release.get('draft') or not release.get('prerelease') or pulled(release):
            continue
        when = notes.parse(release.get('body') or '').get('promote_at')
        if when and dt.datetime.strptime(when, '%Y-%m-%dT%H:%M:%SZ').replace(tzinfo=dt.timezone.utc) <= moment:
            out.append(release)
    out.sort(key=lambda r: doctor.parts(doctor.number(doctor.tag_version(r))) or [0])
    return out


def title(release, pulled_=None):
    name = release.get('name') or ''
    bare = name[len(PULLED):] if name.startswith(PULLED) else name
    return PULLED + bare if pulled_ else bare


def status(releases):
    lines = []
    latest = highest(live(releases))
    if latest is not None:
        result = doctor.report(latest, [r for r in releases if r is not latest])
        lines.append(f'Live: {latest["tag_name"]} ({"ok" if not result["problems"] else "BROKEN: " + result["problems"][0]})')
        downloads = sum(a.get('download_count') or 0 for a in latest.get('assets') or [])
        if downloads:
            lines.append(f'      {downloads} downloads of its files')
    for release in releases:
        if release.get('prerelease') and not release.get('draft'):
            what = 'pulled' if pulled(release) else 'prepared'
            when = notes.parse(release.get('body') or '').get('promote_at')
            lines.append(f'{what.capitalize()}: {release["tag_name"]}' + (f', goes live at {when}' if when else ''))
    return lines


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--repo', default=doctor.REPO)
    parser.add_argument('--releases-json', type=Path)
    commands = parser.add_subparsers(dest='command', required=True)
    promote = commands.add_parser('promote-check')
    promote.add_argument('tag', nargs='?')
    promote.add_argument('--confirmed', action='store_true', help='the owner typed the word promote')
    pull = commands.add_parser('pull-target')
    pull.add_argument('tag', nargs='?')
    when = commands.add_parser('due')
    when.add_argument('--now', required=True)
    naming = commands.add_parser('title')
    naming.add_argument('tag')
    naming.add_argument('--pulled', dest='pulled', action='store_const', const=True)
    naming.add_argument('--unpulled', dest='pulled', action='store_const', const=False)
    commands.add_parser('status')
    args = parser.parse_args(argv)
    try:
        releases = doctor.load_releases(args.repo, args.releases_json)
        if args.command == 'promote-check':
            print(promote_check(releases, args.tag, args.confirmed)['tag_name'])
        elif args.command == 'pull-target':
            release, previous = pull_target(releases, args.tag)
            print(release['tag_name'], previous['tag_name'])
        elif args.command == 'due':
            moment = dt.datetime.strptime(args.now, '%Y-%m-%dT%H:%M:%SZ').replace(tzinfo=dt.timezone.utc)
            for release in due(releases, moment):
                print(release['tag_name'])
        elif args.command == 'title':
            print(title(find(releases, args.tag), args.pulled))
        else:
            print('\n'.join(status(releases)))
    except Refusal as error:
        print(error, file=sys.stderr)
        return 1
    except doctor.NetworkError as error:
        print(f'GitHub could not be reached: {error}', file=sys.stderr)
        return 2
    except ValueError as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())

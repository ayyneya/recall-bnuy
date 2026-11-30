#!/usr/bin/env python3
"""The plan of a Bunni release (updates-v2 spec 10.1, 10.2, 10.4, D.2, D.3, D.7), and its kind contract.

    fork_plan.py plan --output plan.json [--fixture DIR] [--apply] [--repo-root DIR]
    fork_plan.py contract --plan plan.json --facts facts.json --patches patches.json

`plan` decides whether a run does anything and with which version, kind, base and notes. It reads the form (or the
hourly schedule) from the environment, git tags from the checkout, and releases and issues from GitHub. It never
writes to the repository; with --apply it opens or updates the pickup issue of a Recall release (10.2). Without
--apply those issue changes are only listed in plan.json under "actions".

`contract` runs after the build and the patches: a `fix` or `small` that is not what its kind promises fails here,
with one sentence that names the kind that fits.

Environment: EVENT (schedule or workflow_dispatch), KIND, NOTE, NOTE_KO, NOTE_ZH, HEADING, URGENT, ANNOUNCE,
PREPARE, DRY_RUN, AT, RUN_NUMBER, LIVE, AGE_GATE_HOURS, ALWAYS_PREPARE, REPO, UPSTREAM, TRUSTED_SHA, NOW, GH_TOKEN.
Standard library only; run as python3 -I.
"""
import argparse
import datetime as dt
import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parent))
import fork_doctor as doctor  # noqa: E402
import fork_notes as notes  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
KINDS = ('fix', 'small', 'big', 'recall')
BOT = 'github-actions[bot]'
UPSTREAM_TAG = re.compile(r'v[0-9]+\.[0-9]+\.[0-9]+')
PICKUP = re.compile(r'<!-- pickup: tag=(\S+) commit=([0-9a-f]{40}) image=([0-9a-f]{64}) seen=(\S+) -->')
HISTORY_LIMIT = 12
CEILING = {'fix': 3 * 1000 * 1000, 'small': 16 * 1000 * 1000}  # bytes of the patch from the reference release
MIN_AHEAD = dt.timedelta(minutes=30)
MAX_AHEAD = dt.timedelta(days=30)


class PlanError(Exception):
    """The run must stop before anything else happens; the message is one plain sentence for the owner."""


# --- Small helpers ----------------------------------------------------------------------------------------------

def env(name, default=''):
    return os.environ.get(name, default).strip()


def flag(name):
    return env(name).lower() in ('true', '1', 'yes')


def now():
    value = env('NOW')
    if value:
        return parse_time(value)
    return dt.datetime.now(dt.timezone.utc).replace(microsecond=0)


def parse_time(value):
    try:
        moment = dt.datetime.strptime(value, '%Y-%m-%dT%H:%M:%SZ')
    except ValueError as error:
        raise PlanError(f'{value!r} is not a time like 2026-12-05T17:00:00Z.') from error
    return moment.replace(tzinfo=dt.timezone.utc)


def stamp(moment):
    return moment.astimezone(dt.timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


def base_of(version):
    return version.split('-', 1)[0]


def shown(version):
    """How the owner reads a version: 1.6.7-bunni.6 is 1.6.7.6, and the first release on a base is just 1.6.8."""
    return base_of(version) if re.fullmatch(r'[0-9.]+-bunni', version) else doctor.number(version)


def highest(versions):
    best = None
    for version in versions:
        if best is None or doctor.newer(version, best):
            best = version
    return best


def ledger_fields(message):
    """The ledger line of an annotated tag (10.4), or None for tags from before Phase 1A."""
    for line in (message or '').splitlines():
        line = line.strip()
        if line.startswith('kind='):
            fields = dict(pair.partition('=')[::2] for pair in line.split())
            if fields.get('kind') in KINDS:
                return fields
    return None


# --- Where the facts come from ----------------------------------------------------------------------------------

class GitHub:
    """Reads from git and GitHub. Fixture replaces both with recorded JSON (tests)."""

    def __init__(self, repo, upstream, root, trusted):
        self.repo, self.upstream, self.root, self.trusted = repo, upstream, Path(root), trusted

    def git(self, *args):
        return subprocess.run(['git', '-C', str(self.root), *args], check=True, capture_output=True, text=True).stdout

    def tags(self):
        """[{name, merged, message}] for every tag v*-bunni*. `merged`: reachable from the trusted commit."""
        raw = self.git('for-each-ref', 'refs/tags/v*', '--format=%(refname:short)%00%(objecttype)%00%(contents)%01')
        merged = set(self.git('tag', '--merged', self.trusted, 'v*').split())
        out = []
        for record in raw.split('\x01'):
            record = record.strip('\n')
            if not record:
                continue
            name, kind, message = (record.split('\x00') + ['', ''])[:3]
            if '-bunni' not in name:
                continue
            out.append({'name': name, 'merged': name in merged, 'message': message if kind == 'tag' else ''})
        return out

    def releases(self):
        return doctor.load_releases(self.repo)

    def issues(self):
        found = doctor.gh_json(f'repos/{self.repo}/issues?state=open&per_page=100', paginate=True)
        return [i for i in found if 'pull_request' not in i]

    def upstream_latest(self):
        return doctor.gh_json(f'repos/{self.upstream}/releases/latest')

    def upstream_commit(self, tag):
        return doctor.gh_json(f'repos/{self.upstream}/commits/{tag}')['sha']

    def commits(self, since_tag):
        if not since_tag:
            return []
        try:
            out = self.git('log', '--format=%h %s', '--no-merges', f'{since_tag}..{self.trusted}')
        except subprocess.CalledProcessError:
            return []
        return [line for line in out.splitlines() if line.strip()]

    def time_of(self, tag):
        try:
            return self.git('log', '-1', '--format=%cI', tag).strip()
        except subprocess.CalledProcessError:
            return ''


class Fixture(GitHub):
    """The same reads from a folder: tags.json, releases.json, issues.json, upstream.json, commits.json."""

    def __init__(self, folder, trusted):
        super().__init__('ayyneya/recall-bnuy', 'AsherJN/recall', '.', trusted)
        self.folder = Path(folder)

    def read(self, name, default):
        path = self.folder/name
        return json.loads(path.read_text()) if path.exists() else default

    def tags(self):
        return self.read('tags.json', [])

    def releases(self):
        return [r for r in self.read('releases.json', []) if not r.get('draft')]

    def issues(self):
        return self.read('issues.json', [])

    def upstream_latest(self):
        found = self.read('upstream.json', {}).get('latest')
        if found is None:
            raise doctor.NetworkError('no upstream release in the fixture')
        return found

    def upstream_commit(self, tag):
        return self.read('upstream.json', {})['commits'][tag]

    def commits(self, since_tag):
        return self.read('commits.json', [])

    def time_of(self, tag):
        return ''


# --- Inputs -----------------------------------------------------------------------------------------------------

def form():
    """The form's fields, validated (10.1). A bad field stops the run here, before any other job starts."""
    kind = env('KIND') or 'small'
    if kind not in KINDS:
        raise PlanError(f'The kind must be one of {", ".join(KINDS)}.')
    raw = env('NOTE')
    note = None
    if raw or kind != 'recall':
        note = {'en': notes.validate_line(raw, what='The note')}
        for key, name in (('zh', 'NOTE_ZH'), ('ko', 'NOTE_KO')):
            if env(name):
                note[key] = notes.validate_line(env(name), minimum=2, what=f'The {key} note')
    elif env('NOTE_ZH') or env('NOTE_KO'):
        raise PlanError('A Chinese or Korean note needs the English note too.')
    heading = None
    if env('HEADING'):
        text = notes.validate_line(env('HEADING'), minimum=2, maximum=40, what='The heading')
        heading = {'en': text, 'zh': text, 'ko': text}
    announce = flag('ANNOUNCE')
    if announce and kind != 'fix':
        raise PlanError('"Tell people anyway" is only for a fix: a small release already tells, a big one shows What\'s New.')
    at = None
    if env('AT'):
        at = parse_time(env('AT'))
    return {'kind': kind, 'note': note, 'heading': heading, 'urgent': flag('URGENT'), 'announce': announce,
            'prepare': flag('PREPARE') or at is not None, 'dry_run': flag('DRY_RUN'), 'at': at}


# --- The plan ---------------------------------------------------------------------------------------------------

def published(releases):
    """Releases players may be on: live and pre-releases, never drafts."""
    return [r for r in releases if not r.get('draft')]


def live(releases):
    return [r for r in releases if not r.get('draft') and not r.get('prerelease')]


def pulled(release):
    return (release.get('name') or '').startswith('[pulled]')


def next_version(base, tags):
    """10.4: one more than the highest number among git tags v<base>-bunni[.N]; the plain tag counts as 1."""
    numbers = []
    for tag in tags:
        match = re.fullmatch(re.escape(f'v{base}-bunni') + r'(?:\.([0-9]+))?', tag['name'])
        if match:
            numbers.append(int(match.group(1) or 1))
    if not numbers:
        return f'{base}-bunni'
    return f'{base}-bunni.{max(numbers) + 1}'


def predecessor(version, tags):
    """The highest existing tag v*-bunni* below the new version, whatever happened to its release."""
    below = [t for t in tags if doctor.valid_release_version(t['name'][1:]) and doctor.newer(version, t['name'][1:])]
    best = None
    for tag in below:
        if best is None or doctor.newer(tag['name'][1:], best['name'][1:]):
            best = tag
    return best


def carried(kind, urgent, version, tags):
    """quiet-since and urgent-below (10.4)."""
    before = predecessor(version, tags)
    ledger = ledger_fields(before['message']) if before else None
    if kind in ('big', 'recall') or before is None:
        quiet = version
    elif ledger is None:
        quiet = before['name'][1:]  # a tag from before Phase 1A counts as big
    else:
        quiet = ledger.get('quiet-since') or before['name'][1:]
    if urgent:
        below = version
    elif ledger and ledger.get('urgent-below') not in (None, '', '-'):
        below = ledger['urgent-below']
    else:
        below = None
    return quiet, below


def reference(version, base, releases):
    """The highest published release on the same base whose version is below the new one (10.4)."""
    same = [r for r in published(releases) if base_of(doctor.tag_version(r)) == base
            and doctor.valid_release_version(doctor.tag_version(r)) and doctor.newer(version, doctor.tag_version(r))]
    best = None
    for release in same:
        if best is None or doctor.newer(doctor.tag_version(release), doctor.tag_version(best)):
            best = release
    return best


def image_asset(release):
    disk, _ = doctor.image_of(dict(release, draft=False, prerelease=False))
    if disk is None:
        return None
    digest = disk.get('digest') or ''
    return {'asset': disk['name'], 'sha256': digest[7:].lower() if digest.startswith('sha256:') else None,
            'size': disk.get('size')}


def tidy(text):
    """An older page's line as the signed list may hold it: plain, one line, at most 120 characters."""
    text = ' '.join(notes.plain(text).replace('<', '').replace('>', '').replace('`', '').split())
    return text if len(text) <= 120 else text[:119].rstrip() + '…'


def history(version, kind, note, heading, announce, today, releases):
    """D.2: this release first, then live releases below it (not pulled), newest first, at most 12 entries."""
    entries = [{'version': version, 'date': today, 'kind': kind, 'line': note, 'heading': heading, 'announce': announce}]
    older = [r for r in live(releases) if not pulled(r) and doctor.newer(version, doctor.tag_version(r))]
    older.sort(key=lambda r: [int(x) for x in doctor.parts(doctor.number(doctor.tag_version(r))) or [0]], reverse=True)
    for release in older[:HISTORY_LIMIT - 1]:
        page = notes.parse(release.get('body') or '')
        lines = {key: [tidy(text) for text in value][:12] for key, value in page['note'].items()}
        english = lines['en'] or [tidy(text) for text in notes.client_notes(release.get('body') or '', 'en')][:12] \
            or [f'Bunni {shown(doctor.tag_version(release))}']
        line = {'en': english, 'zh': lines['zh'] or english, 'ko': lines['ko'] or english}
        entry = {'version': doctor.tag_version(release), 'date': (release.get('published_at') or '')[:10],
                 'kind': page['kind'] or 'big', 'line': line, 'heading': None, 'announce': False}
        if page.get('heading'):
            entry['heading'] = page['heading']
        entries.append(entry)
    return entries


def code_base(tags, trusted_label):
    """The Recall version underneath the code being released: the base of the highest tag the trusted commit
    contains. A Recall follow-up waiting as a prepared release lives on a side branch, so it does not count."""
    merged = [t['name'][1:] for t in tags if t.get('merged') and doctor.valid_release_version(t['name'][1:])]
    if not merged:
        raise PlanError(f'No release tag is part of {trusted_label}, so the Recall version underneath is unknown.')
    return base_of(highest(merged))


def pickup_issue(issues, tag):
    title = f'Recall {tag[1:]} is out.'
    for issue in issues:
        if (issue.get('user') or {}).get('login') == BOT and (issue.get('title') or '').startswith(title):
            match = PICKUP.search(issue.get('body') or '')
            return issue, (match.groups() if match and match.group(1) == tag else None)
    return None, None


def failure_issue(issues, name):
    return any((i.get('user') or {}).get('login') == BOT and i.get('title') == f'Release failed: {name}' for i in issues)


def held(issues):
    return any(any(label.get('name') == 'hold' for label in i.get('labels') or []) for i in issues)


def recall_image(release):
    version = release['tag_name'][1:]
    for asset in release.get('assets') or []:
        if asset.get('name') == f'Recall-{version}.dmg':
            digest = asset.get('digest') or ''
            if digest.startswith('sha256:') and doctor.HEX64.fullmatch(digest[7:].lower()):
                return asset['name'], digest[7:].lower()
    return None, None


def schedule_gate(source, plan, moment, actions):
    """10.2 for a Recall follow-up. Returns (tag, commit, image digest) to build, or None (with plan['reason'])."""
    latest = source.upstream_latest()
    tag = latest.get('tag_name') or ''
    plan['upstream_tag'] = tag
    if not UPSTREAM_TAG.fullmatch(tag):
        actions.append({'type': 'failure', 'title': f'Release failed: {tag}',
                        'body': f'Recall released {tag!r}. Installed copies compare at most four numbers, so a fork '
                                'version built on it could stop every copy updating. Nothing was built. Decide by hand.'})
        plan['reason'] = f'Recall tag {tag!r} is not a plain version'
        return None
    releases = source.releases()
    # A practice run may follow a Recall release Bunni already has: it exercises the merge, the guard and the
    # engine source, which no other kind does (16.1 ship gate), and publishes nothing.
    practice = plan.get('dry_run', False)
    if not practice and any(doctor.tag_version(r).startswith(tag[1:] + '-bunni') for r in releases):
        plan['reason'] = f'Bunni already has a release on Recall {tag[1:]}'
        return None
    issues = source.issues()
    if not practice and failure_issue(issues, tag):
        plan['reason'] = f'the issue "Release failed: {tag}" is open; close it to try again'
        return None
    automatic = plan['event'] == 'schedule'
    if automatic and held(issues):
        plan['reason'] = 'an issue carries the label hold'
        return None
    name, digest = recall_image(latest)
    if not digest:
        plan['reason'] = f'Recall {tag} has no Recall-{tag[1:]}.dmg with a digest yet'
        return None
    commit = source.upstream_commit(tag)
    issue, record = pickup_issue(issues, tag)
    hours = int(env('AGE_GATE_HOURS') or 24)
    due = moment + dt.timedelta(hours=hours)
    record_line = f'<!-- pickup: tag={tag} commit={commit} image={digest} seen={stamp(moment)} -->'
    if practice:
        return tag, commit, digest
    if issue is None:
        actions.append({'type': 'pickup', 'title': f'Recall {tag[1:]} is out. Bunni follows after {stamp(due)}.',
                        'body': pickup_body(tag, commit, digest, due, source, record_line)})
        if automatic:
            plan['reason'] = f'first sight of Recall {tag}; the pickup issue was opened'
            return None
        return tag, commit, digest
    if record is None or record[1] != commit or record[2] != digest:
        actions.append({'type': 'restart', 'issue': issue['number'], 'record': record_line,
                        'title': f'Recall {tag[1:]} is out. Bunni follows after {stamp(due)}.',
                        'comment': 'Recall moved its tag or replaced its image. The 24 hours start again.'})
        if automatic:
            plan['reason'] = 'Recall moved its tag or replaced its image; the clock starts again'
            return None
        return tag, commit, digest
    plan['pickup_issue'] = issue['number']
    seen = parse_time(record[3])
    if automatic and moment < seen + dt.timedelta(hours=hours):
        plan['reason'] = f'Recall {tag} waits until {stamp(seen + dt.timedelta(hours=hours))}'
        return None
    return tag, commit, digest


def pickup_body(tag, commit, digest, due, source, record):
    return (f'Recall {tag[1:]} is out: https://github.com/{source.upstream}/releases/tag/{tag}\n\n'
            f'Bunni builds on it after {stamp(due)} unless you add the label `hold` to this issue. To ship it now: '
            '`scripts/fork_ship.sh recall`.\n\n'
            f'Recall commit `{commit}`, image SHA-256 `{digest}`. If Recall moves the tag or replaces the image, the '
            'wait starts again.\n\n' + record + '\n')


def make_plan(source, moment):
    event = env('EVENT') or 'workflow_dispatch'
    actions = []
    plan = {'run': False, 'reason': '', 'event': event, 'actions': actions, 'warnings': [], 'commits': [],
            'daily': event == 'schedule' and moment.hour == 3}
    if event == 'schedule':
        if env('LIVE') != 'true':
            plan['reason'] = 'hourly releases are switched off (FORK_RELEASES_LIVE)'
            return plan
        choice = {'kind': 'recall', 'note': None, 'heading': None, 'urgent': False, 'announce': False,
                  'prepare': flag('ALWAYS_PREPARE'), 'dry_run': False, 'at': None}
    else:
        choice = form()
    kind = choice['kind']
    plan['dry_run'] = choice['dry_run']
    if choice['at'] is not None and not choice['dry_run']:
        if choice['at'] < moment + MIN_AHEAD:
            raise PlanError('A release time must be at least 30 minutes ahead.')
        if choice['at'] > moment + MAX_AHEAD:
            raise PlanError('A release time must be within 30 days.')
    tags = source.tags()
    releases = source.releases()
    upstream = None
    if kind == 'recall':
        gate = schedule_gate(source, plan, moment, actions)
        if gate is None:
            return plan
        tag, commit, digest = gate
        base = tag[1:]
        upstream = {'tag': tag, 'commit': commit, 'image_sha256': digest}
    else:
        base = code_base(tags, 'bnuy')
    real = next_version(base, tags)
    if not doctor.valid_release_version(real):
        raise PlanError(f'{real} is not a version installed copies can compare.')
    for release in live(releases):
        if not doctor.newer(real, doctor.tag_version(release)):
            raise PlanError(f'{real} would not be newer than the live release {doctor.tag_version(release)}.')
    ref = reference(real, base, releases)
    if kind == 'recall' and ref is not None and not choice['dry_run']:
        raise PlanError(f'Bunni already has {doctor.tag_version(ref)} on Recall {base}; a Recall follow-up starts a new base.')
    if kind != 'recall' and ref is None:
        raise PlanError(f'There is no release on Recall {base} yet, so the first one must be kind recall.')
    quiet, below = carried(kind, choice['urgent'], real, tags)
    run_number = env('RUN_NUMBER') or '0'
    version = f'{real}-dry.{run_number}' if choice['dry_run'] else real
    note = choice['note'] or {'en': f'Updated to Recall {base}'}
    note = {'en': note['en'], 'zh': note.get('zh') or note['en'], 'ko': note.get('ko') or note['en']}
    note = {key: value if isinstance(value, list) else [value] for key, value in note.items()}
    if ref is not None:
        engine = image_asset(ref)
        engine_image = {'repo': source.repo, 'tag': ref['tag_name'], 'asset': engine['asset'] if engine else None,
                        'sha256': engine['sha256'] if engine else None, 'kind': 'fork'}
    else:
        engine_image = None
    if kind == 'recall':
        engine_image = {'repo': source.upstream, 'tag': upstream['tag'], 'asset': f'Recall-{base}.dmg',
                        'sha256': upstream['image_sha256'], 'kind': 'recall'}
    last_live = None
    for release in live(releases):
        if last_live is None or doctor.newer(doctor.tag_version(release), doctor.tag_version(last_live)):
            last_live = release
    plan.update({
        'run': True, 'kind': kind, 'version': version, 'real_version': real,
        'tag': f'dry-{run_number}' if choice['dry_run'] else f'v{real}', 'release_tag': f'v{real}',
        'dry_run': choice['dry_run'], 'prepare': choice['prepare'], 'urgent': choice['urgent'],
        'announce': choice['announce'], 'at': stamp(choice['at']) if choice['at'] else None,
        'note': note, 'heading': choice['heading'], 'base': base,
        'upstream_tag': upstream['tag'] if upstream else None,
        'upstream_commit': upstream['commit'] if upstream else None,
        'upstream_image_sha256': upstream['image_sha256'] if upstream else None,
        'reference': {'tag': ref['tag_name'], 'version': doctor.tag_version(ref)} if ref else None,
        'quiet_since': quiet, 'urgent_below': below, 'trusted_sha': env('TRUSTED_SHA') or None,
        'ledger': {'kind': kind, 'urgent': 1 if choice['urgent'] else 0, 'quiet-since': quiet,
                   'urgent-below': below or '-', 'base': base},
        'engine_image': engine_image,
        'last_live': last_live['tag_name'] if last_live else None,
        'history': history(version, kind, note, choice['heading'], choice['announce'],
                           moment.strftime('%Y-%m-%d'), releases),
        'bases': patch_candidates(real, releases),
    })
    plan['commits'] = source.commits(last_live['tag_name'] if last_live else None)
    warn(plan, source, releases, moment, kind, real, base)
    return plan


def patch_candidates(version, releases):
    """Who will probably get a patch: published releases with patch code below the new version, newest first.
    The patches job decides for real (fork_patches.py); this is for the printed plan."""
    found = [doctor.tag_version(r) for r in published(releases)
             if doctor.dialect(doctor.tag_version(r)) == 'delta1' and doctor.newer(version, doctor.tag_version(r))]
    found.sort(key=lambda v: doctor.parts(doctor.number(v)) or [0], reverse=True)
    return found[:8]


def warn(plan, source, releases, moment, kind, version, base):
    warnings = plan['warnings']
    if kind != 'recall':
        try:
            upstream = source.upstream_latest().get('tag_name') or ''
        except doctor.NetworkError:
            upstream = ''
        if UPSTREAM_TAG.fullmatch(upstream) and doctor.is_newer(upstream[1:], base):
            warnings.append(f'Recall {upstream[1:]} is out; this release stays on Recall {base}.')
    newest = max((r.get('published_at') or '' for r in live(releases)), default='')
    if newest and not plan['urgent']:
        try:
            age = moment - dt.datetime.strptime(newest, '%Y-%m-%dT%H:%M:%SZ').replace(tzinfo=dt.timezone.utc)
        except ValueError:
            age = dt.timedelta(days=1)
        if age < dt.timedelta(hours=20):
            hours = int(age.total_seconds() // 3600)
            warnings.append(f'The last release is only {hours} hour{"" if hours == 1 else "s"} old. Players are '
                            'asked for each release; tick urgent only if it matters.')
    for release in published(releases):
        other = doctor.tag_version(release)
        if not release.get('prerelease') or pulled(release):
            continue
        if base_of(other) == base and doctor.newer(version, other) and plan.get('last_live') and \
                doctor.newer(other, plan['last_live'][1:]):
            warnings.append(f'{other} is prepared and not promoted, and this release contains it: every player is '
                            'asked, as for a big release.')
        elif base_of(other) != base and doctor.is_newer(base_of(other), base):
            warnings.append(f'{other} (a Recall follow-up) is waiting for promote: ship this on Recall {base}, '
                            'or promote it first.')


# --- Printing ---------------------------------------------------------------------------------------------------

def printed(plan):
    if not plan['run']:
        return f'Nothing to release: {plan["reason"]}.\n'
    lines = []
    practice = ' (practice run: publishes nothing)' if plan['dry_run'] else ''
    lines.append(f'Next release   {plan["real_version"]}  (shown as {shown(plan["real_version"])}), kind {plan["kind"]}'
                 f'{", urgent" if plan["urgent"] else ""}{practice}')
    engine = 'from Recall\'s own image' if plan['kind'] == 'recall' else \
        f'the same engine as {shown(plan["reference"]["version"])}' if plan['reference'] else 'unknown'
    lines.append(f'Based on       Recall {plan["base"]}, {engine}')
    since = shown(plan['last_live'][1:]) if plan['last_live'] else 'nothing'
    commits = '   '.join(plan['commits'][:8]) + (f'   (+{len(plan["commits"]) - 8} more)' if len(plan['commits']) > 8 else '')
    lines.append(f'Contains       {len(plan["commits"])} commit(s) since {since} (the last live release):  {commits}')
    if plan['bases']:
        lines.append(f'Patches from   {", ".join(shown(v) for v in plan["bases"])} (older versions download the full '
                     'image, 251 MB)')
    else:
        lines.append('Patches from   none: everyone downloads the full image')
    if plan['kind'] in ('fix', 'small') and plan['quiet_since'] != plan['real_version']:
        lines.append(f'Quiet for      players on {shown(plan["quiet_since"])} or newer; older copies are asked, as '
                     'for a big release')
    else:
        lines.append('Quiet for      nobody: every player is asked, as for a big release')
    lines.append(f'Players see    "{plan["note"]["en"][0]}"' + (f' (heading: {plan["heading"]["en"]})' if plan['heading'] else ''))
    if plan['announce']:
        lines.append('Afterwards     What\'s New opens once on "Since then" (tell people anyway)')
    if plan['at']:
        lines.append(f'Goes live      {plan["at"]} (UTC), up to about half an hour later; prepared until then')
    elif plan['prepare'] and not plan['dry_run']:
        lines.append('Goes live      when you run scripts/fork_ship.sh promote (prepared: players see nothing yet)')
    for warning in plan['warnings']:
        lines.append(f'Warning        {warning}')
    return '\n'.join(lines) + '\n'


# --- Issue side effects (--apply) -------------------------------------------------------------------------------

def gh(*args, input_=None):
    subprocess.run(['gh', *args], check=True, input=input_, text=True, capture_output=True)


def apply_actions(plan, repo):
    for action in plan['actions']:
        if action['type'] in ('pickup', 'failure'):
            gh('label', 'create', 'hold', '--repo', repo, '--force', '--description', 'Pause the Recall follow-up')
            gh('issue', 'create', '--repo', repo, '--title', action['title'], '--body-file', '-', input_=action['body'])
        elif action['type'] == 'restart':
            issue = doctor.gh_json(f'repos/{repo}/issues/{action["issue"]}')
            body = PICKUP.sub(action['record'], issue.get('body') or '') if PICKUP.search(issue.get('body') or '') \
                else (issue.get('body') or '') + '\n\n' + action['record'] + '\n'
            gh('issue', 'edit', str(action['issue']), '--repo', repo, '--title', action['title'], '--body-file', '-',
               input_=body)
            gh('issue', 'comment', str(action['issue']), '--repo', repo, '--body', action['comment'])
        elif action['type'] == 'comment':
            gh('issue', 'comment', str(action['issue']), '--repo', repo, '--body', action['comment'])


def still_watching(source, plan):
    """The daily run comments on the newest open pickup issue, so silence means the schedule has stopped (10.2)."""
    try:
        issues = source.issues()
    except doctor.NetworkError:
        return
    pickups = [i for i in issues if (i.get('user') or {}).get('login') == BOT and PICKUP.search(i.get('body') or '')]
    if pickups:
        newest = max(pickups, key=lambda i: i.get('number', 0))
        plan['actions'].append({'type': 'comment', 'issue': newest['number'],
                                'comment': 'Still watching: the hourly job is running.'})


# --- The kind contract ------------------------------------------------------------------------------------------

def contract(plan, facts, patches):
    """10.4. Returns a list of plain sentences; empty means the build is what its kind promises."""
    kind, problems = plan['kind'], []
    if plan.get('announce') and kind != 'fix':
        problems.append('"Tell people anyway" is only for a fix.')
    ref = plan.get('reference')
    if kind == 'recall':
        if ref is not None and not plan.get('dry_run'):
            problems.append(f'A Recall follow-up must start a new base, but {ref["version"]} is already on it.')
        return problems
    if ref is None:
        return [f'There is no release on Recall {plan["base"]} to compare with, so this must be kind recall.']
    if kind == 'big':
        return problems
    bases = {b['version']: b for b in patches.get('bases') or []}
    base = bases.get(ref['version'])
    if base is None:
        return [f'{ref["version"]} could not be read, so this cannot be checked as a {kind}. Use big.']
    if base.get('engine_sha256') != facts.get('engine_sha256'):
        problems.append(f'The game engine changed since {ref["version"]}, so this is not a {kind}. Use big.')
    if base.get('minimum_macos') != facts.get('minimum_macos'):
        problems.append(f'The minimum macOS changed since {ref["version"]}, so this is not a {kind}. Use big.')
    if kind == 'fix' and base.get('entitlements_sha256') != facts.get('entitlements_sha256'):
        problems.append(f'The app\'s permissions changed since {ref["version"]}, so this is not a fix. Use small or big.')
    patch = next((p for p in patches.get('patches') or [] if p.get('from') == ref['version']), None)
    if patch is None:
        problems.append(f'There is no patch from {ref["version"]}, so players would download 251 MB. Use big.')
    elif patch['bytes'] > CEILING[kind]:
        better = 'small' if kind == 'fix' and patch['bytes'] <= CEILING['small'] else 'big'
        problems.append(f'The patch from {ref["version"]} is {patch["bytes"] / 1e6:.1f} MB, more than a {kind} '
                        f'allows ({CEILING[kind] / 1e6:.0f} MB). Use {better}.')
    return problems


# --- Command line -----------------------------------------------------------------------------------------------

def write_outputs(plan):
    output = os.environ.get('GITHUB_OUTPUT')
    if output:
        with open(output, 'a') as file:
            for key in ('run', 'version', 'real_version', 'kind', 'tag', 'dry_run', 'prepare', 'daily', 'upstream_tag'):
                value = plan.get(key)
                file.write(f'{key}={str(value).lower() if isinstance(value, bool) else value or ""}\n')
    summary = os.environ.get('GITHUB_STEP_SUMMARY')
    if summary:
        with open(summary, 'a') as file:
            file.write('### Plan\n\n```\n' + printed(plan) + '```\n')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    planning = commands.add_parser('plan')
    planning.add_argument('--output', type=Path, required=True)
    planning.add_argument('--fixture', type=Path)
    planning.add_argument('--apply', action='store_true')
    planning.add_argument('--repo-root', type=Path, default=ROOT)
    checking = commands.add_parser('contract')
    checking.add_argument('--plan', type=Path, required=True)
    checking.add_argument('--facts', type=Path, required=True)
    checking.add_argument('--patches', type=Path, required=True)
    args = parser.parse_args(argv)
    if args.command == 'contract':
        plan, facts = json.loads(args.plan.read_text()), json.loads(args.facts.read_text())
        problems = contract(plan, facts, json.loads(args.patches.read_text()))
        for problem in problems:
            print(f'Kind contract: {problem}', file=sys.stderr)
        return 1 if problems else 0
    trusted = env('TRUSTED_SHA') or 'HEAD'
    source = Fixture(args.fixture, trusted) if args.fixture else \
        GitHub(env('REPO') or doctor.REPO, env('UPSTREAM') or 'AsherJN/recall', args.repo_root, trusted)
    try:
        moment = now()
        plan = make_plan(source, moment)
        if plan.get('daily'):
            still_watching(source, plan)
        if args.apply:
            apply_actions(plan, source.repo)
    except (PlanError, notes.PageError) as error:
        print(f'fork_plan.py: {error}', file=sys.stderr)
        return 1
    except doctor.NetworkError as error:
        print(f'fork_plan.py: GitHub could not be reached: {error}', file=sys.stderr)
        return 2
    except subprocess.CalledProcessError as error:
        print(f'fork_plan.py: {" ".join(error.cmd)} failed: {(error.stderr or "").strip()}', file=sys.stderr)
        return 1
    args.output.write_text(json.dumps(plan, ensure_ascii=False, indent=1) + '\n')
    sys.stdout.write(printed(plan))
    write_outputs(plan)
    return 0


if __name__ == '__main__':
    sys.exit(main())

#!/usr/bin/env python3
"""Build Bunni, unsigned, for a release on the fork (updates-v2 spec 4.4, 9.4). The workflow signs and packages it
on another machine.

    fork_release.py --plan plan.json --output DIR [--engine-cache DIR] [--upstream-team TEAM]
    fork_release.py --tag v1.6.7 --version 1.6.7-bunni --output DIR [--runtime-archive FILE]   (a local build)

With --plan (the release workflow), the engine comes from the image the plan names: the fork's own latest release
for fix, small and big, verified with the fork's certificate pin before it is used, or Recall's release image for
a Recall follow-up, verified as Apple-notarised from Recall's team and with the digest recorded in the pickup issue.
Either way the engine archive must be the one app/Resources/release.json pins. The signed metadata of 4.4 goes into
Info.plist, file modes are made regular, and the main executable is stripped (its unstripped copy is kept for
crash reports). facts.json says what was built, for the kind contract.

A local build (--tag/--version) keeps today's behaviour: the engine from Recall's release of that tag, and the
metadata of a big release.
"""
import argparse
import datetime as dt
import hashlib
import json
import os
import plistlib
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Its name in Finder and the Dock, as the window title says it (Brand.windowTitle, Bunni.appFile).
NAME = 'Recall (Bunni)'
IDENTIFIER = 'org.overwatch2mac.launcher.bunni'
UPSTREAM = 'AsherJN/recall'
EXECUTABLE = 'Recall'
# The certificate every installed copy accepts (fork-release.yml pins the same SHA-1 after signing).
LEAF = '26df528b7852fe567b835e08371499b7415d5dd9'
FORK_REQUIREMENT = f'identifier "{IDENTIFIER}" and certificate leaf = H"{LEAF}"'
# Raised by hand by a release that renames or removes a settings key, or changes a file in the data folder in a way
# an older build cannot read (4.4). Rollback never crosses a change.
DATA_VERSION = 1
# The Windows compiler of Recall's controller check (build_native_app.py, docs/BUILDING.md), pinned.
MINGW = 'llvm-mingw-20251216-ucrt-macos-universal'
MINGW_URL = f'https://github.com/mstorsjo/llvm-mingw/releases/download/20251216/{MINGW}.tar.xz'
MINGW_SHA256 = '38bb5e48ec3e0ce95fb901f4efff0bd6ffa966d1b32539a6510af816a959d160'
HISTORY_LIMIT = 12
LANGUAGES = {'en': 'en', 'ko': 'ko', 'zh': 'zh-Hans'}
MACHO = {b'\xcf\xfa\xed\xfe', b'\xce\xfa\xed\xfe', b'\xca\xfe\xba\xbe', b'\xbe\xba\xfe\xca', b'\xfe\xed\xfa\xcf',
         b'\xfe\xed\xfa\xce'}


class BuildError(Exception):
    """The build must not go on; one plain sentence."""


def run(*args, **options):
    print('+', ' '.join(str(a) for a in args), flush=True)
    return subprocess.run([str(a) for a in args], check=True, **options)


def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as file:
        for chunk in iter(lambda: file.read(1 << 22), b''):
            digest.update(chunk)
    return digest.hexdigest()


def pinned_engine():
    release = json.loads((ROOT/'app/Resources/release.json').read_text())
    return release['runtimeSHA256'].lower()


def pinned_archives():
    """{archive name: SHA-256} of every engine the app carries; the default one, runtime.tar.gz, comes first."""
    release = json.loads((ROOT/'app/Resources/release.json').read_text())
    archives = {release['runtimeArchive']: release['runtimeSHA256'].lower()}
    for item in (release.get('engines') or {}).values():
        archives[item['archive']] = item['sha256'].lower()
    return archives


# --- The engine -------------------------------------------------------------------------------------------------

def attached(image):
    """Mount an image read-only; returns (mount point, detach)."""
    mount = Path(tempfile.mkdtemp(prefix='engine-mount-'))
    run('hdiutil', 'attach', '-nobrowse', '-readonly', '-noautoopen', '-mountpoint', mount, image)
    return mount, lambda: run('hdiutil', 'detach', mount, '-force')


def engine_from_image(source, folder_out, names, upstream_team=None):
    """9.4: download the image the plan names, check its digest, verify the app's signature, copy its engines."""
    kind = source['kind']
    if not source.get('sha256') or not re.fullmatch(r'[0-9a-f]{64}', source['sha256']):
        raise BuildError(f'The plan has no SHA-256 for {source.get("asset")}, so the engine cannot be trusted.')
    if kind == 'recall' and not re.fullmatch(r'[A-Z0-9]{10}', upstream_team or ''):
        raise BuildError("Recall's team identifier is not set in the workflow (UPSTREAM_TEAM), so Recall's image "
                         'cannot be verified.')
    with tempfile.TemporaryDirectory() as folder:
        run('gh', 'release', 'download', source['tag'], '--repo', source['repo'], '--pattern', source['asset'],
            '--dir', folder)
        image = Path(folder)/source['asset']
        found = sha256(image)
        if found != source['sha256']:
            raise BuildError(f'{source["asset"]} has SHA-256 {found}, not the {source["sha256"]} the plan recorded.')
        mount, detach = attached(image)
        try:
            if kind == 'recall':
                app = mount/'Recall.app'
                requirement = f'anchor apple generic and certificate leaf[subject.OU] = "{upstream_team}" and notarized'
            else:
                app = mount/f'{NAME}.app'
                requirement = FORK_REQUIREMENT
            run('codesign', '--verify', '--deep', '--strict', f'-R={requirement}', app)
            for name in names:
                if not (app/'Contents/Resources'/name).is_file():
                    raise BuildError(f'{source["asset"]} has no {name}, which release.json pins.')
                shutil.copy2(app/'Contents/Resources'/name, Path(folder_out)/name)
        finally:
            detach()


def engine(plan, cache, upstream_team):
    """The engine archives for this build, checked against release.json after every fetch, the cache included.
    Returns the default one; the others lie beside it, where build_native_app.py looks.
    A Recall follow-up always takes them from Recall's image: its source doesn't name its engines (release.json there
    is an old one), so with the cache a follow-up whose pins nobody updated would ship the engines of the release before."""
    pins = pinned_archives()
    folder = ROOT/'runtime'
    folder.mkdir(exist_ok=True)

    def cached(name):
        return Path(cache)/f'engine-{pins[name]}.tar.gz' if cache else None

    missing = []
    for name in pins:
        if plan['engine_image']['kind'] != 'recall' and cached(name) and cached(name).exists() and sha256(cached(name)) == pins[name]:
            print(f'{name} from the cache ({pins[name][:12]})', flush=True)
            shutil.copy2(cached(name), folder/name)
        else:
            missing.append(name)
    if missing:
        engine_from_image(plan['engine_image'], folder, missing, upstream_team)
    for name in missing:
        found = sha256(folder/name)
        if found != pins[name]:
            raise BuildError(f'{name} from {plan["engine_image"]["asset"]} has SHA-256 {found}, but release.json pins '
                             f'{pins[name]}. A fix, small or big release keeps the engine of the release before it; a new '
                             'engine comes only with a Recall follow-up, after app/Resources/release.json names it.')
        if cached(name):
            cached(name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(folder/name, cached(name))
    return folder/next(iter(pins))


def fetch_upstream_engine(tag, folder_out):
    """A local build: the engines inside Recall's official image, checked against its published SHA-256."""
    with tempfile.TemporaryDirectory() as folder:
        run('gh', 'release', 'download', tag, '--repo', UPSTREAM, '--pattern', 'Recall-*', '--dir', folder)
        image = next(Path(folder).glob('*.dmg'))
        if sha256(image) != image.with_name(image.name + '.sha256').read_text().split()[0]:
            raise BuildError(f'{image.name} does not match its published SHA-256')
        mount, detach = attached(image)
        try:
            for name in pinned_archives():
                shutil.copy2(mount/'Recall.app/Contents/Resources'/name, folder_out/name)
        finally:
            detach()


# --- Signed metadata (4.4, D.2) ---------------------------------------------------------------------------------

def plain_line(text, what, maximum=120):
    if not isinstance(text, str) or not text.strip() or len(text.strip()) > maximum or '\n' in text \
            or any(c in text for c in '<>`'):
        raise BuildError(f'{what} is not one plain line of at most {maximum} characters: {text!r}')
    return text.strip()


def lines_by_language(note, what):
    out = {}
    for short, key in LANGUAGES.items():
        value = note.get(short) or note.get(key) or note['en']
        value = [value] if isinstance(value, str) else list(value)
        if not 1 <= len(value) <= 12:
            raise BuildError(f'{what} ({key}) must have 1 to 12 lines.')
        out[key] = [plain_line(line, what) for line in value]
    return out


def history(entries):
    if not 1 <= len(entries) <= HISTORY_LIMIT:
        raise BuildError(f'The update history must have 1 to {HISTORY_LIMIT} entries.')
    out = []
    for entry in entries:
        if not re.fullmatch(r'[0-9]{4}-[0-9]{2}-[0-9]{2}', entry.get('date') or ''):
            raise BuildError(f'The history entry for {entry.get("version")} has no date.')
        item = {'version': plain_line(entry['version'], 'A history version', 64), 'date': entry['date'],
                'kind': entry['kind'] if entry.get('kind') in ('fix', 'small', 'big', 'recall') else 'big',
                'line': lines_by_language(entry['line'], f'The history line of {entry["version"]}'),
                'announce': bool(entry.get('announce'))}
        if entry.get('heading'):
            item['heading'] = {key: plain_line(entry['heading'].get(short) or entry['heading']['en'],
                                               'A history heading', 40)
                               for short, key in LANGUAGES.items()}
        out.append(item)
    return out


def metadata(plan, built_at):
    """The Info.plist keys of 4.4 and D.2, from the plan."""
    keys = {
        'UpdateKind': plan['kind'],
        'UpdateUrgent': bool(plan['urgent']),
        'UpdateQuietSince': plan['quiet_since'],
        'UpdateBuiltAt': built_at,
        'UpdateBase': plan['base'],
        'UpdateNotes': lines_by_language(plan['note'], 'The note'),
        'UpdateDataVersion': DATA_VERSION,
        'UpdateHistory': history(plan['history']),
        # This app applies update patches of format 1 (fork_delta.py makes them only from such bases). From the
        # Phase 1B-b client on: UpdatePatchFormat = 2 instead.
        'BunniDeltaFormat': 1,
    }
    if plan.get('urgent_below'):
        keys['UpdateUrgentBelow'] = plan['urgent_below']
    if plan.get('announce'):
        keys['UpdateAnnounce'] = 1
    return keys


# --- The bundle -------------------------------------------------------------------------------------------------

def regular_modes(app):
    """4.2: 0755 for Mach-O and #! files and folders, 0644 for every other file. Prints what it changed."""
    changed = []
    for folder, names, files in os.walk(app):
        for name in names + files:
            path = Path(folder)/name
            info = path.lstat()
            if stat.S_ISLNK(info.st_mode):
                continue
            if stat.S_ISDIR(info.st_mode):
                want = 0o755
            else:
                with open(path, 'rb') as file:
                    head = file.read(4)
                want = 0o755 if head in MACHO or head[:2] == b'#!' else 0o644
            if stat.S_IMODE(info.st_mode) != want:
                changed.append(f'{oct(stat.S_IMODE(info.st_mode))} -> {oct(want)}  {path.relative_to(app)}')
                os.chmod(path, want)
    os.chmod(app, 0o755)
    for line in changed:
        print('mode', line, flush=True)
    return len(changed)


def strip(app, symbols):
    """9.4: the shipped executable without local symbols and debug notes; the unstripped one goes into a zip."""
    executable = app/'Contents/MacOS'/EXECUTABLE
    before = executable.stat().st_size
    with zipfile.ZipFile(symbols, 'w', zipfile.ZIP_DEFLATED) as archive:
        archive.write(executable, EXECUTABLE)
    run('codesign', '--remove-signature', executable)
    run('xcrun', 'strip', '-x', '-S', executable)
    return before, executable.stat().st_size


def compiler():
    """LLVM-MinGW in runtime/toolchains, downloaded once and checked against its pin."""
    toolchains = ROOT/'runtime/toolchains'
    if (toolchains/MINGW/'bin/x86_64-w64-mingw32-clang').exists():
        return
    toolchains.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=toolchains) as folder:
        archive = Path(folder)/'llvm-mingw.tar.xz'
        run('curl', '--fail', '--location', '--silent', '--show-error', '--retry', '3', '--output', archive, MINGW_URL)
        found = sha256(archive)
        if found != MINGW_SHA256:
            raise BuildError(f'{MINGW}.tar.xz has SHA-256 {found}, not the pinned {MINGW_SHA256}.')
        run('tar', '-xJf', archive, '-C', folder)
        (Path(folder)/MINGW).rename(toolchains/MINGW)


def build_app(output, runtime_archive, version, extra_info):
    sys.path.insert(0, str(ROOT/'scripts'))
    from build_native_app import ENTITLEMENTS
    workspace = ROOT/'runtime/dxmt'
    if not (workspace/'dxmt-source').exists():
        run(sys.executable, ROOT/'scripts/build_portable_dxmt.py', '--workspace', workspace, '--source-only')
    compiler()
    shutil.rmtree(output, ignore_errors=True)
    output.mkdir(parents=True)
    run(sys.executable, ROOT/'scripts/build_native_app.py', '--output', output/'Recall.app', '--workspace', workspace,
        '--runtime-archive', runtime_archive)
    app = output/f'{NAME}.app'
    (output/'Recall.app').rename(app)
    info_path = app/'Contents/Info.plist'
    info = plistlib.loads(info_path.read_bytes())
    # Its own app ID, so macOS gives Bunni its own permissions (Input Monitoring, Microphone) beside Recall's; the game,
    # its shaders and the Battle.net sign-in stay in the shared data folder (Bunni.adoptRecallSettings).
    info.update(CFBundleIdentifier=IDENTIFIER, CFBundleName=NAME, CFBundleDisplayName=NAME,
                CFBundleShortVersionString=version, **extra_info)
    info_path.write_bytes(plistlib.dumps(info))
    (output/'app.entitlements').write_bytes(plistlib.dumps(ENTITLEMENTS))
    # The same fingerprint fork_delta.base_facts reads back from a signed base, so the fix contract compares like with like.
    from fork_delta import entitlements_digest
    return app, info, entitlements_digest(ENTITLEMENTS)


def release_build(args):
    plan = json.loads(args.plan.read_text())
    if not plan.get('run'):
        raise BuildError('The plan says there is nothing to release.')
    built_at = int(os.environ.get('BUILT_AT') or dt.datetime.now(dt.timezone.utc).timestamp())
    keys = metadata(plan, built_at)
    archive = engine(plan, args.engine_cache, args.upstream_team or os.environ.get('UPSTREAM_TEAM'))
    app, info, entitlements = build_app(args.output, archive, plan['version'], keys)
    modes = regular_modes(app)
    before, after = strip(app, args.output/f'Recall-{plan["version"]}.symbols.zip')
    facts = {'version': plan['version'], 'kind': plan['kind'], 'base': plan['base'], 'built_at': built_at,
             'engine_sha256': pinned_engine(), 'minimum_macos': info.get('LSMinimumSystemVersion'),
             'entitlements_sha256': entitlements, 'modes_changed': modes,
             'executable_bytes': {'before_strip': before, 'after_strip': after}}
    (args.output/'facts.json').write_text(json.dumps(facts, indent=1) + '\n')
    print(json.dumps(facts, indent=1), flush=True)


def local_build(args):
    archive = args.runtime_archive or ROOT/'runtime/runtime.tar.gz'
    if not args.runtime_archive:
        archive.parent.mkdir(exist_ok=True)
        fetch_upstream_engine(args.tag, archive.parent)
    build_app(args.output, archive, args.version, {'BunniDeltaFormat': 1})


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--plan', type=Path, help="the release workflow's plan.json")
    parser.add_argument('--engine-cache', type=Path, help='a folder kept between runs, keyed by the engine hash')
    parser.add_argument('--upstream-team', help="Recall's Apple team identifier (default: $UPSTREAM_TEAM)")
    parser.add_argument('--tag', help="a local build: Recall's release, such as v1.6.3")
    parser.add_argument('--version', help='a local build: such as 1.6.7-bunni')
    parser.add_argument('--runtime-archive', type=Path, help='a local build: use this engine, and the other beside it, instead of fetching them')
    parser.add_argument('--output', type=Path, default=ROOT/'runtime/build/fork')
    args = parser.parse_args(argv)
    try:
        if args.plan:
            release_build(args)
        elif args.tag and args.version:
            local_build(args)
        else:
            parser.error('give --plan, or --tag and --version')
    except BuildError as error:
        print(f'fork_release.py: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())

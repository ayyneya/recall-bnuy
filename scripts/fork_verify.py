#!/usr/bin/env python3
"""The last check before publishing (updates-v2 spec 10.3 job `verify`, 10.4, 10.6 step 2, D.2).

    fork_verify.py --plan plan.json --build DIR --signed DIR --patches DIR --approved-sha SHA --output DIR
                   [--recall-notes FILE] [--releases-json FILE] [--skip-mount]

1. The signed image holds the app that was built: same files (signatures aside), the version, and the signed
   update keys read back exactly as the plan asked; its signature passes the leaf pin.
2. The kind contract (10.4): a fix or small that is not what its kind promises stops here, naming the kind that fits.
3. The release page (4.3), built with scripts/fork_notes.py from the plan and, for a Recall follow-up, Recall's notes.
4. publish.json: exactly the files to publish (image, its .sha256, the symbols zip, each patch) with their sizes
   and SHA-256, copied into DIR beside plan.json and body.md.
5. fork_doctor.py on that folder: what every installed version would be offered, by the installed copies' rules.

Exit 0 only when all of it holds. Run as python3 -I on macOS (step 1 mounts the image; --skip-mount for tests).
"""
import argparse
import hashlib
import json
import plistlib
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.append(str(Path(__file__).resolve().parent))
import fork_doctor as doctor  # noqa: E402
import fork_notes as notes  # noqa: E402
import fork_plan as plans  # noqa: E402
import fork_release as build  # noqa: E402

NAME = build.NAME


def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as file:
        for chunk in iter(lambda: file.read(1 << 22), b''):
            digest.update(chunk)
    return digest.hexdigest()


def tree(app):
    """Every path in the bundle except the signature files, which signing adds."""
    out = set()
    for path in Path(app).rglob('*'):
        relative = path.relative_to(app).as_posix()
        if '_CodeSignature' in relative.split('/') or relative.endswith('/CodeResources'):
            continue
        out.add(relative + ('/' if path.is_dir() and not path.is_symlink() else ''))
    return out


def check_app(signed_app, built_app, plan, facts):
    problems = []
    info = plistlib.loads((Path(signed_app)/'Contents/Info.plist').read_bytes())
    if info.get('CFBundleShortVersionString') != plan['version']:
        problems.append(f'the signed app is {info.get("CFBundleShortVersionString")}, not {plan["version"]}')
    if info.get('CFBundleIdentifier') != build.IDENTIFIER:
        problems.append(f'the signed app is {info.get("CFBundleIdentifier")}')
    wanted = build.metadata(plan, facts['built_at'])
    for key, value in wanted.items():
        if info.get(key) != value:
            problems.append(f'the signed key {key} is {info.get(key)!r}, not {value!r}')
    for key in ('UpdatePatchFormat', 'UpdateRestoreMode'):
        if key in info:
            problems.append(f'the signed app carries {key}, which this phase never writes')
    only_signed, only_built = tree(signed_app) - tree(built_app), tree(built_app) - tree(signed_app)
    for path in sorted(only_signed)[:10]:
        problems.append(f'only in the signed app: {path}')
    for path in sorted(only_built)[:10]:
        problems.append(f'only in the build: {path}')
    return problems


def mounted_check(image, built_app, plan, facts):
    point = Path(tempfile.mkdtemp(prefix='verify-'))
    subprocess.run(['hdiutil', 'attach', '-nobrowse', '-readonly', '-noautoopen', '-mountpoint', str(point), str(image)],
                   check=True, capture_output=True)
    try:
        app = point/f'{NAME}.app'
        problems = check_app(app, built_app, plan, facts)
        result = subprocess.run(['codesign', '--verify', '--deep', '--strict', f'-R={build.FORK_REQUIREMENT}', str(app)],
                                capture_output=True, text=True)
        if result.returncode != 0:
            problems.append(f'the signed app fails the leaf pin: {result.stderr.strip()}')
        return problems
    finally:
        subprocess.run(['hdiutil', 'detach', str(point), '-force'], capture_output=True)


def page(plan, facts, recall_notes):
    fields = {'base': plan['base'], 'kind': plan['kind'], 'urgent': plan['urgent'], 'quiet_since': plan['quiet_since'],
              'urgent_below': plan.get('urgent_below'), 'minimum_macos': facts['minimum_macos'],
              'note': plan['note'], 'heading': plan.get('heading'), 'promote_at': plan.get('at'), 'patches_off': False}
    return notes.build(fields, recall_notes)


def publish_files(plan, signed, build_folder, patches):
    version = plan['version']
    names = [Path(signed)/f'Recall-{version}.dmg', Path(signed)/f'Recall-{version}.dmg.sha256',
             Path(build_folder)/f'Recall-{version}.symbols.zip']
    names += [Path(patches)/p['file'] for p in patches_record(patches)['patches']]
    return names


def patches_record(patches):
    path = Path(patches)/'patches.json'
    return json.loads(path.read_text()) if path.exists() else {'patches': [], 'skipped': [], 'bases': []}


def verify(args):
    plan = json.loads(args.plan.read_text())
    facts = json.loads((args.build/'facts.json').read_text())
    record = patches_record(args.patches)
    problems, warnings = [], []
    if facts.get('version') != plan['version']:
        problems.append(f'the build is {facts.get("version")}, not {plan["version"]}')
    image = args.signed/f'Recall-{plan["version"]}.dmg'
    checksum = (args.signed/f'{image.name}.sha256').read_text().split()
    if checksum[:2] != [sha256(image), image.name]:
        problems.append(f'{image.name}.sha256 does not match the image')
    if not args.skip_mount:
        problems += mounted_check(image, args.build/f'{NAME}.app', plan, facts)
    problems += [f'kind contract: {p}' for p in plans.contract(plan, facts, record)]
    if plan['kind'] in ('big', 'recall') and plan.get('reference') and not any(
            p['from'] == plan['reference']['version'] for p in record['patches']):
        warnings.append(f'no patch from {plan["reference"]["version"]}: its players download the full image')
    recall = args.recall_notes.read_text() if args.recall_notes else ''
    output = args.output
    shutil.rmtree(output, ignore_errors=True)
    output.mkdir(parents=True)
    try:
        body = page(plan, facts, recall)
    except notes.PageError as error:
        problems.append(f'release page: {error}')
        body = None
    files = []
    for path in publish_files(plan, args.signed, args.build, args.patches):
        if not path.exists():
            problems.append(f'{path.name} is missing')
            continue
        shutil.copy2(path, output/path.name)
        files.append({'name': path.name, 'bytes': path.stat().st_size, 'sha256': sha256(path)})
    shutil.copy2(args.plan, output/'plan.json')
    (output/'publish.json').write_text(json.dumps({'version': plan['version'], 'tag': plan['tag'],
                                                    'approved_sha': args.approved_sha, 'files': files,
                                                    'body_sha256': hashlib.sha256((body or '').encode()).hexdigest()},
                                                   indent=1) + '\n')
    if body is not None:
        (output/'body.md').write_text(body)
        release, _ = doctor.planned_release(output)
        releases = doctor.load_releases(doctor.REPO, args.releases_json)
        others = [r for r in releases if r.get('tag_name') != release['tag_name']]
        result = doctor.report(release, others, practice=bool(plan.get('dry_run')), expected_note=plan['note'])
        doctor.print_report(result)
        problems += [f'doctor: {p}' for p in result['problems']]
    for line in warnings:
        print(f'warning: {line}')
    return problems


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--plan', type=Path, required=True)
    parser.add_argument('--build', type=Path, required=True, help="the build job's folder (facts.json, the app)")
    parser.add_argument('--signed', type=Path, required=True, help="the sign job's folder (image and .sha256)")
    parser.add_argument('--patches', type=Path, required=True)
    parser.add_argument('--approved-sha', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--recall-notes', type=Path)
    parser.add_argument('--releases-json', type=Path)
    parser.add_argument('--skip-mount', action='store_true', help='tests only')
    args = parser.parse_args(argv)
    try:
        problems = verify(args)
    except doctor.NetworkError as error:
        print(f'fork_verify.py: GitHub could not be reached: {error}', file=sys.stderr)
        return 2
    except (OSError, KeyError, ValueError, build.BuildError, subprocess.CalledProcessError) as error:
        print(f'fork_verify.py: {error}', file=sys.stderr)
        return 1
    for line in problems:
        print(f'fork_verify.py: {line}', file=sys.stderr)
    if not problems:
        print(f'fork_verify.py: {json.loads(args.plan.read_text())["version"]} is ready to publish')
    return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main())

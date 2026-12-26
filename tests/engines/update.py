#!/usr/bin/env python3
"""An installation of an older app updated to this one's engine, with the real engines and the older app's own worker.

Nothing appears on screen and no Battle.net or game is involved (see run.py). In a new folder the older app's worker
installs its engine and prepares the Windows environment. Then this app's worker does what its first launch after the
update does (install-runtime, prepare), and small Windows programs run on the new engine. Then the older app, still on
the Mac, puts its own engine back: once stopping before it prepared the environment, which left mixed system files
that counted as ready (December 26, 2026), and once finishing. This app must come out right after both.

  python3 tests/engines/update.py --old <older app> --fex <fex archive> --rosetta <rosetta archive> --output <new folder>
"""
import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from run import Check, engine_of  # noqa: E402


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--old', type=Path, required=True, help='the older app; it is only read')
    parser.add_argument('--fex', type=Path, required=True)
    parser.add_argument('--rosetta', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True, help='a new folder for the installation and the results')
    args = parser.parse_args()
    contents = args.old.resolve() / 'Contents'
    pins = json.loads((contents / 'Resources/release.json').read_text())
    old = {'kind': 'rosetta', 'version': pins['runtimeVersion'], 'sha256': pins['runtimeSHA256'],
           'archive': contents / 'Resources' / pins['runtimeArchive']}
    new, other = engine_of(args.fex.resolve()), engine_of(args.rosetta.resolve())
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    check = Check(output)
    check.other = lambda engine: other
    workers = {'old': contents / 'Helpers/ow2-setup', 'new': check.worker}

    def app(which, engine, prepare=True):
        check.worker = workers[which]
        code, events = check.setup('install-runtime', '--archive', engine['archive'], '--sha256', engine['sha256'], '--version', engine['version'])
        check.note(code == 0 and events and events[-1].get('stage') == 'runtime_ready', f'the {which} app installs {engine["version"]}', json.dumps(events[-1:]))
        if prepare:
            code, events = check.setup('prepare')
            check.note(code == 0 and events and events[-1].get('stage') == 'environment_ready', f'the {which} app prepares the environment', json.dumps(events[-1:]))
        check.worker = workers['new']

    app('old', old)
    if check.failed:
        raise SystemExit('The older installation could not be made; nothing else was run.')
    saved = check.root / 'environment/drive_c/users/Public/kept.txt'
    saved.write_text('a file from before the update')
    for step in ('update', 'the old app stopped halfway, then this one', 'the old app finished, then this one'):
        if step != 'update':
            app('old', old, prepare='finished' in step)
            state = json.loads((check.root / 'state.json').read_text())
            check.note(state['active_runtime'] == old['version'], f'{step}: the old engine was in use again')
        app('new', new)
        check.kept(new, step)
        check.note(saved.exists(), f'{step}: files in the environment are kept')
        check.programs_run(new, offline=True)
    (output / 'results.json').write_text(json.dumps(check.results, indent=1) + '\n')
    print(f'{len(check.results)} checks, {check.failed} failed')
    return 1 if check.failed else 0


if __name__ == '__main__':
    sys.exit(main())

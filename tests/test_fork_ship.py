"""The owner's one command (scripts/fork_ship.sh; updates-v2 spec 10.7, D.5, D.6, D.7).

`gh` is replaced by a stub that serves the recorded releases of 2026-11-30 and logs every change it is asked for;
a throwaway git repository stands in for the checkout. Nothing here reaches GitHub.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
RELEASES = json.loads((ROOT/'tests/fixtures/fork/releases-2026-11-30.json').read_text())

STUB = r'''#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:]
folder = os.environ['STUB_DIR']
releases = json.load(open(os.path.join(folder, 'releases.json')))
with open(os.path.join(folder, 'log'), 'a') as log:
    log.write(json.dumps(args) + '\n')
def find(tag):
    return next(r for r in releases if r['tag_name'] == tag)
if args[0] == 'api':
    if any('/releases?' in a for a in args):
        for r in releases:
            print(json.dumps(r))
    elif args[-1].endswith('/releases/latest'):
        print(json.dumps(next(r for r in releases if not r.get('prerelease'))))
    sys.exit(0)
if args[:2] == ['release', 'view']:
    tag = args[2] if not args[2].startswith('--') else next(r for r in releases if not r.get('prerelease'))['tag_name']
    field = args[args.index('--json') + 1]
    release = find(tag)
    if field == 'tagName':
        print(release['tag_name'])
    elif field == 'name':
        print(release['name'])
    elif field == 'body':
        print(release['body'])
    elif field == 'assets':
        print(sum(a.get('download_count', 0) for a in release['assets']))
    sys.exit(0)
if args[:2] == ['release', 'edit']:
    sys.exit(0)
sys.exit(0)
'''


class Ship(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        folder = Path(self.folder.name)
        (folder/'bin').mkdir()
        (folder/'bin/gh').write_text(STUB)
        (folder/'bin/gh').chmod(0o755)
        (folder/'releases.json').write_text(json.dumps(RELEASES))
        self.checkout = folder/'repo'
        shutil.copytree(ROOT/'scripts', self.checkout/'scripts',
                        ignore=shutil.ignore_patterns('__pycache__', '*.c', 'portable*', 'build_*'))
        for command in (['init', '-q', '-b', 'main'], ['config', 'user.email', 't@example.com'],
                        ['config', 'user.name', 't'], ['add', '-A'], ['commit', '-q', '-m', 'x']):
            subprocess.run(['git', '-C', str(self.checkout), *command], check=True, capture_output=True)
        self.env = dict(os.environ, PATH=f'{folder/"bin"}:{os.environ["PATH"]}', STUB_DIR=str(folder),
                        TMPDIR=str(folder))

    def tearDown(self):
        self.folder.cleanup()

    def ship(self, *args):
        return subprocess.run(['bash', str(self.checkout/'scripts/fork_ship.sh'), *args], env=self.env,
                              capture_output=True, text=True, timeout=60)

    def changes(self):
        path = Path(self.folder.name)/'log'
        calls = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
        return [c for c in calls if c[:2] == ['release', 'edit']]

    def test_usage_and_refusals(self):
        self.assertEqual(self.ship().returncode, 2)
        result = self.ship('fix')
        self.assertEqual(result.returncode, 1)
        self.assertIn('Give the line', result.stderr)
        result = self.ship('fix', 'Fixed the theme editor closing by itself', '--urgent')
        self.assertIn('Switch to bnuy first', result.stderr)
        self.assertIn('Unknown option', self.ship('fix', 'x', '--loud').stderr)
        self.assertIn('not a time', self.ship('big', 'Themes you can share', '--at', 'tomorrow evening').stderr)
        self.assertEqual(self.changes(), [])

    def test_pull(self):
        result = self.ship('pull')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('Pulled v1.6.7-bunni.6. Latest is v1.6.7-bunni.5 again.', result.stdout)
        edits = self.changes()
        self.assertEqual(edits[0][:3], ['release', 'edit', 'v1.6.7-bunni.5'])
        self.assertIn('--latest', edits[0])
        self.assertEqual(edits[1][:3], ['release', 'edit', 'v1.6.7-bunni.6'])
        self.assertIn('[pulled] ' + RELEASES[0]['name'], edits[1])

    def test_note_goes_through_the_builder_and_the_doctor(self):
        result = self.ship('note', '--ko', '디스코드 카드 업데이트')
        self.assertEqual(result.returncode, 0, result.stderr)
        edits = self.changes()
        self.assertEqual(len(edits), 1)
        written = Path(edits[0][edits[0].index('--notes-file') + 1]).read_text()
        self.assertIn('## 새로운 기능\n\n- 디스코드 카드 업데이트', written)
        self.assertIn('Installing games', written)  # Recall's section is kept

    def test_note_with_every_line(self):
        result = self.ship('note', 'v1.6.7-bunni.6', '--line', 'Discord card update', '--line', 'Fixed wrong numbers',
                           '--zh-line', '更新了 Discord 卡片', '--ko-line', '디스코드 카드 업데이트')
        self.assertEqual(result.returncode, 0, result.stderr)
        edits = self.changes()
        self.assertEqual(edits[0][:3], ['release', 'edit', 'v1.6.7-bunni.6'])
        written = Path(edits[0][edits[0].index('--notes-file') + 1]).read_text()
        self.assertIn("## What's new\n\n- Discord card update\n- Fixed wrong numbers", written)
        self.assertIn('- 更新了 Discord 卡片', written)
        self.assertIn('## 새로운 기능\n\n- 디스코드 카드 업데이트', written)

    def test_known_issue_needs_a_new_page(self):
        result = self.ship('issue', 'The theme editor can close by itself.')
        self.assertEqual(result.returncode, 1)
        self.assertIn('before the new pipeline', result.stderr)
        self.assertEqual(self.changes(), [])


if __name__ == '__main__':
    unittest.main()

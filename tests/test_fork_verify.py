"""The last check before publishing (scripts/fork_verify.py; updates-v2 spec 10.3, 10.4, 10.6).

Made-up build, signed and patch folders for a fix after the live 1.6.7-bunni.6; the image is not mounted (that part
needs a Mac), so this pins the contract, the page, publish.json and the doctor's verdict.
"""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
sys.path.insert(0, str(ROOT/'tests'))
import fork_plan as fp  # noqa: E402
import fork_verify as fv  # noqa: E402
import test_fork_plan as tp  # noqa: E402

RELEASES = ROOT/'tests/fixtures/fork/releases-2026-11-30.json'
ENGINE = '9' * 64


class Verify(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        root = Path(self.folder.name)
        facts = root/'facts'
        facts.mkdir()
        for name, value in (('tags', tp.TAGS), ('releases', tp.RELEASES), ('issues', []),
                            ('upstream', {'latest': {'tag_name': 'v1.6.7', 'assets': []}}), ('commits', [])):
            (facts/f'{name}.json').write_text(json.dumps(value))
        environment = dict(tp.FORM, KIND='fix', NOTE='Fixed the rank picture in matches')
        with mock.patch.dict(os.environ, environment):
            self.plan = fp.make_plan(fp.Fixture(facts, 'HEAD'), fp.now())
        self.paths = {name: root/name for name in ('build', 'signed', 'patches', 'out')}
        for name in ('build', 'signed', 'patches'):
            self.paths[name].mkdir()
        version = self.plan['version']
        (root/'plan.json').write_text(json.dumps(self.plan))
        (self.paths['build']/'facts.json').write_text(json.dumps({
            'version': version, 'built_at': 1, 'engine_sha256': ENGINE, 'minimum_macos': '26.5',
            'entitlements_sha256': 'p' * 64}))
        (self.paths['build']/f'Recall-{version}.symbols.zip').write_bytes(b'symbols')
        image = self.paths['signed']/f'Recall-{version}.dmg'
        image.write_bytes(b'image' * 2_000_000)  # 10 MB: a patch may be at most half of it
        (self.paths['signed']/f'{image.name}.sha256').write_text(f'{hashlib.sha256(image.read_bytes()).hexdigest()}  {image.name}\n')
        self.patch(900_000)

    def tearDown(self):
        self.folder.cleanup()

    def patch(self, size, engine=ENGINE):
        version = self.plan['version']
        name = f'Recall-{version}.from-1.6.7-bunni.6.delta1'
        (self.paths['patches']/name).write_bytes(b'p' * size)
        (self.paths['patches']/'patches.json').write_text(json.dumps({
            'version': version, 'skipped': [],
            'patches': [{'from': '1.6.7-bunni.6', 'to': version, 'format': 1, 'file': name, 'bytes': size}],
            'bases': [{'version': '1.6.7-bunni.6', 'engine_sha256': engine, 'minimum_macos': '26.5',
                       'entitlements_sha256': 'p' * 64}]}))

    def run_verify(self):
        args = ['--plan', str(Path(self.folder.name)/'plan.json'), '--build', str(self.paths['build']),
                '--signed', str(self.paths['signed']), '--patches', str(self.paths['patches']),
                '--approved-sha', 'a' * 40, '--output', str(self.paths['out']), '--releases-json', str(RELEASES),
                '--skip-mount']
        return fv.main(args)

    def test_good_fix(self):
        self.assertEqual(self.run_verify(), 0)
        publish = json.loads((self.paths['out']/'publish.json').read_text())
        self.assertEqual([f['name'] for f in publish['files']], [
            'Recall-1.6.7-bunni.7.dmg', 'Recall-1.6.7-bunni.7.dmg.sha256', 'Recall-1.6.7-bunni.7.symbols.zip',
            'Recall-1.6.7-bunni.7.from-1.6.7-bunni.6.delta1'])
        body = (self.paths['out']/'body.md').read_text()
        self.assertIn('<!-- update: kind=fix urgent=0 quiet-since=1.6.7-bunni.6 -->', body)
        self.assertIn('<!-- minimum-macos: 26.5 -->', body)

    def test_contract_failures(self):
        self.patch(5_000_000)
        self.assertEqual(self.run_verify(), 1)
        self.patch(900_000, engine='0' * 64)
        self.assertEqual(self.run_verify(), 1)

    def test_bad_checksum(self):
        version = self.plan['version']
        (self.paths['signed']/f'Recall-{version}.dmg.sha256').write_text('0' * 64 + f'  Recall-{version}.dmg\n')
        self.assertEqual(self.run_verify(), 1)


if __name__ == '__main__':
    unittest.main()

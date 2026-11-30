"""The release doctor (scripts/fork_doctor.py; updates-v2 spec 10.6, L1-L6).

The installed copies' rules are ported from UpdateService.swift and BunniUpdate.swift; these tests pin the port on
the live fork releases recorded on 2026-11-30 and on made-up releases that break one rule each.
"""
import copy
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
import fork_doctor as doctor  # noqa: E402
import fork_notes as notes  # noqa: E402

RELEASES = json.loads((ROOT/'tests/fixtures/fork/releases-2026-11-30.json').read_text())
DIGEST = 'sha256:' + 'a' * 64


def asset(name, size):
    return {'name': name, 'size': size, 'digest': DIGEST, 'state': 'uploaded',
            'browser_download_url': f'https://github.com/{doctor.REPO}/releases/download/x/{name}'}


def new_release(version='1.6.7-bunni.7', **page):
    fields = {'base': '1.6.7', 'kind': 'fix', 'urgent': False, 'quiet_since': '1.6.7-bunni.6',
              'minimum_macos': '26.0', 'note': {'en': 'Fixed the rank picture in matches'}}
    fields.update(page)
    return {'tag_name': f'v{version}', 'name': '', 'draft': False, 'prerelease': False,
            'body': notes.build(fields, '- A line of Recall\'s'),
            'assets': [asset(f'Recall-{version}.dmg', 250_000_000),
                       asset(f'Recall-{version}.from-1.6.7-bunni.6.delta1', 900_000),
                       asset(f'Recall-{version}.from-1.6.7-bunni.5.delta1', 1_200_000)]}


class Rules(unittest.TestCase):
    def test_version_numbers(self):
        self.assertEqual(doctor.number('1.6.7-bunni.6'), '1.6.7.6')
        self.assertEqual(doctor.number('1.6.7-bunni'), '1.6.7.0')
        self.assertEqual(doctor.number('1.6.3-bnuy.2'), '1.6.3.2')
        self.assertTrue(doctor.newer('1.6.8-bunni', '1.6.7-bunni.6'))
        self.assertTrue(doctor.newer('1.6.7-bunni.10', '1.6.7-bunni.9'))
        self.assertFalse(doctor.newer('1.6.7-bunni.7-dry.41', '1.6.7-bunni.6'))  # practice builds compare as nothing
        self.assertFalse(doctor.valid_release_version('1.6.7-bunni.6.1'))
        self.assertFalse(doctor.valid_release_version('1.6.7.1-bunni'))  # five numbers: installed copies give up

    def test_groups(self):
        self.assertEqual([doctor.dialect(v) for v in ('1.6.7-bunni', '1.6.7-bunni.3', '1.6.7-bunni.4')],
                         ['image', 'image', 'delta1'])

    def test_kind_as_seen_by_each_version(self):
        page = {'kind': 'fix', 'urgent': False, 'quiet_since': '1.6.7-bunni.6', 'urgent_below': None}
        self.assertEqual(doctor.effective_kind(page, '1.6.7-bunni.6'), ('fix', False))
        self.assertEqual(doctor.effective_kind(page, '1.6.7-bunni.5'), ('big', False))
        self.assertEqual(doctor.effective_kind(dict(page, urgent_below='1.6.7-bunni.6'), '1.6.7-bunni.5'), ('big', True))
        self.assertEqual(doctor.effective_kind({}, '1.6.7-bunni.6'), ('big', False))


class LiveReleases(unittest.TestCase):
    def test_latest_live_release(self):
        result = doctor.report(RELEASES[0], RELEASES)
        self.assertEqual(result['problems'], [])
        offered = {v['installed']: (v['via'], v['bytes']) for v in result['versions']}
        self.assertEqual(offered['1.6.7-bunni.5'], ('patch', 782_972))
        self.assertEqual(offered['1.6.7-bunni.4'], ('patch', 922_724))
        for old in ('1.6.7-bunni', '1.6.7-bunni.2', '1.6.7-bunni.3'):
            self.assertEqual(offered[old][0], 'image')
        self.assertEqual(result['minimum_macos'], '26.5')  # Recall's comment inside the old page, read first
        self.assertTrue(any('ko copies' in w for w in result['warnings']))


class NewReleases(unittest.TestCase):
    def test_good_release(self):
        result = doctor.report(new_release(), RELEASES)
        self.assertEqual(result['problems'], [])
        offered = {v['installed']: v for v in result['versions']}
        self.assertEqual(offered['1.6.7-bunni.6']['via'], 'patch')
        self.assertEqual(offered['1.6.7-bunni.6']['kind'], 'fix')
        self.assertEqual(offered['1.6.7-bunni.5']['kind'], 'big')
        self.assertEqual(offered['1.6.7-bunni.4']['via'], 'image')
        self.assertEqual(result['notes']['ko'], ['Fixed the rank picture in matches'])

    def broken(self, release, rule):
        problems, _ = doctor.check_release(release, RELEASES)
        self.assertTrue(any(p.startswith(rule) for p in problems), problems)

    def test_not_newer(self):
        self.broken(new_release('1.6.7-bunni.6'), 'L2')
        self.broken(new_release('1.6.7-bunni.6.1'), 'L2')

    def test_two_images(self):
        release = new_release()
        release['assets'].append(asset('Bunni-1.6.7-bunni.7.dmg', 250_000_000))
        self.broken(release, 'L3')

    def test_patch_too_big_or_misnamed(self):
        release = new_release()
        release['assets'][1]['size'] = 200_000_000
        self.broken(release, 'L5')
        release = new_release()
        release['assets'][1]['name'] = 'Recall-1.6.7-bunni.7-from-1.6.7-bunni.6.delta1'
        self.broken(release, 'L5')
        release = new_release()
        release['assets'].append(copy.deepcopy(release['assets'][1]))
        self.broken(release, 'L5')

    def test_page_rules(self):
        release = new_release()
        release['body'] = release['body'].replace('## From Recall 1.6.7', 'From Recall')
        self.broken(release, 'page')
        problems, _ = doctor.check_release(new_release(), RELEASES, expected_note={'en': 'Some other line we planned'})
        self.assertTrue(any('planned line' in p for p in problems))

    def test_practice_build_is_never_offered(self):
        release = new_release('1.6.7-bunni.7-dry.41')
        result = doctor.report(release, RELEASES, practice=True)
        self.assertFalse(any(v['offered'] for v in result['versions']))
        self.assertFalse([p for p in result['problems'] if p.startswith('practice')])


if __name__ == '__main__':
    unittest.main()

"""The release plan (scripts/fork_plan.py; updates-v2 spec 10.1, 10.2, 10.4, D.2).

Runs on recorded facts: the live fork releases of 2026-11-30, the fork's tags, and a made-up Recall 1.6.8. Nothing
here touches the network or git.
"""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
import fork_plan as fp  # noqa: E402

RELEASES = json.loads((ROOT/'tests/fixtures/fork/releases-2026-11-30.json').read_text())
TAGS = [{'name': f'v1.6.7-bunni{n}', 'merged': True, 'message': ''} for n in ('', '.2', '.3', '.4', '.5', '.6')]
IMAGE = 'a' * 64
COMMIT = 'b' * 40
RECALL = {'tag_name': 'v1.6.8', 'assets': [{'name': 'Recall-1.6.8.dmg', 'size': 260_000_000,
                                            'digest': 'sha256:' + IMAGE, 'state': 'uploaded',
                                            'browser_download_url': 'https://example.com/Recall-1.6.8.dmg'}]}
FORM = {'EVENT': 'workflow_dispatch', 'NOW': '2026-11-30T20:00:00Z', 'RUN_NUMBER': '41'}


def pickup(seen, commit=COMMIT, image=IMAGE):
    return {'number': 9, 'user': {'login': fp.BOT}, 'labels': [], 'title': 'Recall 1.6.8 is out. Bunni follows after x',
            'body': f'text\n<!-- pickup: tag=v1.6.8 commit={commit} image={image} seen={seen} -->\n'}


class Planning(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.facts(tags=TAGS, releases=RELEASES, issues=[], upstream={'latest': {'tag_name': 'v1.6.7', 'assets': []}},
                   commits=['abc1234 Fix the rank picture'])

    def tearDown(self):
        self.folder.cleanup()

    def facts(self, **files):
        for name, value in files.items():
            Path(self.folder.name, f'{name}.json').write_text(json.dumps(value))

    def plan(self, **environment):
        values = dict(FORM, **environment)
        keys = ('EVENT KIND NOTE NOTE_KO NOTE_ZH HEADING URGENT ANNOUNCE PREPARE DRY_RUN AT RUN_NUMBER LIVE '
                'AGE_GATE_HOURS ALWAYS_PREPARE TRUSTED_SHA NOW').split()
        clean = {k: v for k, v in os.environ.items() if k not in keys}
        with mock.patch.dict(os.environ, dict(clean, **values), clear=True):
            source = fp.Fixture(self.folder.name, 'HEAD')
            return fp.make_plan(source, fp.now())

    def test_fix(self):
        plan = self.plan(KIND='fix', NOTE='Fixed the rank picture in matches')
        self.assertTrue(plan['run'])
        self.assertEqual((plan['version'], plan['tag'], plan['base']), ('1.6.7-bunni.7', 'v1.6.7-bunni.7', '1.6.7'))
        self.assertEqual(plan['quiet_since'], '1.6.7-bunni.6')  # .6 has no ledger, so it counts as big
        self.assertIsNone(plan['urgent_below'])
        self.assertEqual(plan['reference']['version'], '1.6.7-bunni.6')
        self.assertEqual(plan['engine_image']['sha256'], 'a7026b707b349b3231a5fff16fb9a003eb37965cf33337917f60dd2ce3863450')
        self.assertEqual(plan['bases'], ['1.6.7-bunni.6', '1.6.7-bunni.5', '1.6.7-bunni.4'])
        self.assertEqual(plan['note']['ko'], ['Fixed the rank picture in matches'])
        self.assertEqual([h['version'] for h in plan['history']][:3], ['1.6.7-bunni.7', '1.6.7-bunni.6', '1.6.7-bunni.5'])
        self.assertEqual(plan['history'][1]['kind'], 'big')
        self.assertIn('Quiet for      players on 1.6.7.6 or newer', fp.printed(plan))

    def test_ledger_carries_quiet_since_and_urgent_below(self):
        ledger = 'kind=fix urgent=1 quiet-since=1.6.7-bunni.6 urgent-below=1.6.7-bunni.7 base=1.6.7'
        self.facts(tags=TAGS + [{'name': 'v1.6.7-bunni.7', 'merged': True, 'message': ledger}])
        plan = self.plan(KIND='small', NOTE='Added a new card line')
        self.assertEqual((plan['version'], plan['quiet_since'], plan['urgent_below']),
                         ('1.6.7-bunni.8', '1.6.7-bunni.6', '1.6.7-bunni.7'))
        plan = self.plan(KIND='big', NOTE='A whole new look for Bunni')
        self.assertEqual(plan['quiet_since'], '1.6.7-bunni.8')

    def test_practice_run(self):
        plan = self.plan(KIND='small', NOTE='Fixed the rank picture', DRY_RUN='true')
        self.assertEqual((plan['version'], plan['tag'], plan['real_version']),
                         ('1.6.7-bunni.7-dry.41', 'dry-41', '1.6.7-bunni.7'))

    def test_form_is_checked(self):
        for environment in ({'KIND': 'huge', 'NOTE': 'Fixed the rank picture'}, {'KIND': 'fix'},
                            {'KIND': 'fix', 'NOTE': 'Thanks @someone for this'},
                            {'KIND': 'big', 'NOTE': 'Fixed the rank picture', 'ANNOUNCE': 'true'},
                            {'KIND': 'fix', 'NOTE': 'Fixed the rank picture', 'AT': '2026-11-30T20:10:00Z'},
                            {'KIND': 'fix', 'NOTE': 'Fixed the rank picture', 'AT': '2027-02-01T20:00:00Z'},
                            {'KIND': 'fix', 'NOTE': 'Fixed the rank picture', 'AT': 'tomorrow'},
                            {'KIND': 'fix', 'NOTE': 'Fixed the rank picture', 'HEADING': 'x' * 41}):
            with self.subTest(environment=environment), self.assertRaises((fp.PlanError, fp.notes.PageError)):
                self.plan(**environment)

    def test_scheduled_release(self):
        plan = self.plan(KIND='fix', NOTE='Fixed the rank picture', AT='2026-12-01T17:00:00Z', ANNOUNCE='true',
                         HEADING='Hotfix')
        self.assertTrue(plan['prepare'])
        self.assertEqual(plan['at'], '2026-12-01T17:00:00Z')
        self.assertEqual(plan['history'][0]['heading']['en'], 'Hotfix')
        self.assertTrue(plan['history'][0]['announce'])

    def test_a_manual_release_needs_a_tag_on_the_branch(self):
        self.facts(tags=[dict(t, merged=False) for t in TAGS])
        with self.assertRaises(fp.PlanError):
            self.plan(KIND='fix', NOTE='Fixed the rank picture')

    def test_warnings(self):
        plan = self.plan(KIND='small', NOTE='Fixed the rank picture', NOW='2026-11-29T22:00:00Z')
        self.assertTrue(any('1 hour old' in w for w in plan['warnings']))
        self.facts(upstream={'latest': RECALL, 'commits': {'v1.6.8': COMMIT}})
        plan = self.plan(KIND='small', NOTE='Fixed the rank picture')
        self.assertTrue(any('Recall 1.6.8 is out' in w for w in plan['warnings']))


class RecallFollowUp(Planning):
    def setUp(self):
        super().setUp()
        self.facts(upstream={'latest': RECALL, 'commits': {'v1.6.8': COMMIT}})

    def test_switched_off(self):
        plan = self.plan(EVENT='schedule')
        self.assertFalse(plan['run'])
        self.assertIn('switched off', plan['reason'])

    def test_waits_a_day_after_first_sight(self):
        plan = self.plan(EVENT='schedule', LIVE='true', NOW='2026-12-01T03:00:00Z')
        self.assertFalse(plan['run'])
        self.assertTrue(plan['daily'])
        self.assertEqual([a['type'] for a in plan['actions']], ['pickup'])
        self.facts(issues=[pickup('2026-12-01T03:00:00Z')])
        self.assertFalse(self.plan(EVENT='schedule', LIVE='true', NOW='2026-12-01T20:00:00Z')['run'])
        plan = self.plan(EVENT='schedule', LIVE='true', NOW='2026-12-02T04:00:00Z')
        self.assertTrue(plan['run'])
        self.assertEqual((plan['version'], plan['kind'], plan['quiet_since']), ('1.6.8-bunni', 'recall', '1.6.8-bunni'))
        self.assertEqual(plan['note']['en'], ['Updated to Recall 1.6.8'])
        self.assertEqual(plan['engine_image'], {'repo': 'AsherJN/recall', 'tag': 'v1.6.8', 'asset': 'Recall-1.6.8.dmg',
                                                'sha256': IMAGE, 'kind': 'recall'})
        self.assertIn('Next release   1.6.8-bunni  (shown as 1.6.8)', fp.printed(plan))

    def test_moved_tag_restarts_the_wait(self):
        self.facts(issues=[pickup('2026-12-01T03:00:00Z', commit='c' * 40)])
        plan = self.plan(EVENT='schedule', LIVE='true', NOW='2026-12-02T04:00:00Z')
        self.assertFalse(plan['run'])
        self.assertEqual(plan['actions'][0]['type'], 'restart')

    def test_hold_and_failure_stop_it(self):
        held = dict(pickup('2026-12-01T03:00:00Z'), labels=[{'name': 'hold'}])
        self.facts(issues=[held])
        self.assertFalse(self.plan(EVENT='schedule', LIVE='true', NOW='2026-12-02T04:00:00Z')['run'])
        self.assertTrue(self.plan(KIND='recall', NOW='2026-12-02T04:00:00Z')['run'])  # by hand, hold does not apply
        failed = {'number': 10, 'user': {'login': fp.BOT}, 'labels': [], 'title': 'Release failed: v1.6.8', 'body': ''}
        self.facts(issues=[pickup('2026-12-01T03:00:00Z'), failed])
        self.assertFalse(self.plan(KIND='recall', NOW='2026-12-02T04:00:00Z')['run'])

    def test_odd_recall_tag_is_not_built(self):
        self.facts(upstream={'latest': dict(RECALL, tag_name='v1.6.8.1'), 'commits': {}})
        plan = self.plan(EVENT='schedule', LIVE='true')
        self.assertFalse(plan['run'])
        self.assertEqual(plan['actions'][0]['type'], 'failure')

    def test_not_twice(self):
        self.facts(releases=[dict(RELEASES[0], tag_name='v1.6.8-bunni')] + RELEASES)
        self.assertFalse(self.plan(KIND='recall')['run'])

    def test_practice_of_a_followed_release(self):
        self.facts(upstream={'latest': dict(RECALL, tag_name='v1.6.7', assets=[dict(RECALL['assets'][0], name='Recall-1.6.7.dmg')]),
                             'commits': {'v1.6.7': COMMIT}})
        self.assertFalse(self.plan(KIND='recall')['run'])
        plan = self.plan(KIND='recall', DRY_RUN='true')
        self.assertEqual((plan['run'], plan['version'], plan['kind']), (True, '1.6.7-bunni.7-dry.41', 'recall'))
        self.assertEqual(plan['actions'], [])
        self.assertEqual(fp.contract(plan, {}, {}), [])


class Contract(unittest.TestCase):
    plan = {'kind': 'fix', 'base': '1.6.7', 'announce': False,
            'reference': {'tag': 'v1.6.7-bunni.6', 'version': '1.6.7-bunni.6'}}
    facts = {'engine_sha256': 'e', 'minimum_macos': '26.0', 'entitlements_sha256': 'p'}
    patches = {'bases': [{'version': '1.6.7-bunni.6', 'engine_sha256': 'e', 'minimum_macos': '26.0',
                          'entitlements_sha256': 'p'}],
               'patches': [{'from': '1.6.7-bunni.6', 'bytes': 900_000}]}

    def test_good_fix(self):
        self.assertEqual(fp.contract(self.plan, self.facts, self.patches), [])

    def test_too_big_for_a_fix(self):
        patches = dict(self.patches, patches=[{'from': '1.6.7-bunni.6', 'bytes': 5_000_000}])
        self.assertIn('Use small', fp.contract(self.plan, self.facts, patches)[0])
        self.assertEqual(fp.contract(dict(self.plan, kind='small'), self.facts, patches), [])

    def test_engine_and_permissions(self):
        self.assertIn('engine', fp.contract(self.plan, dict(self.facts, engine_sha256='x'), self.patches)[0])
        self.assertIn('permissions', fp.contract(self.plan, dict(self.facts, entitlements_sha256='x'), self.patches)[0])
        self.assertEqual(fp.contract(dict(self.plan, kind='small'), dict(self.facts, entitlements_sha256='x'),
                                     self.patches), [])
        self.assertEqual(fp.contract(dict(self.plan, kind='big'), dict(self.facts, engine_sha256='x'), self.patches), [])

    def test_recall_must_start_a_base(self):
        self.assertTrue(fp.contract(dict(self.plan, kind='recall'), self.facts, self.patches))
        self.assertEqual(fp.contract(dict(self.plan, kind='recall', reference=None), self.facts, self.patches), [])


if __name__ == '__main__':
    unittest.main()

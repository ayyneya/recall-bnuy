"""Promote, pull and timed releases (scripts/fork_releases.py; updates-v2 spec 10.7, D.7).

The live releases of 2026-11-30 plus made-up prepared and pulled ones.
"""
import datetime as dt
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
sys.path.insert(0, str(ROOT/'tests'))
import fork_releases as fr  # noqa: E402
import test_fork_doctor as td  # noqa: E402

RELEASES = td.RELEASES


def prepared(version='1.6.7-bunni.7', **changes):
    release = dict(td.new_release(version, **changes), prerelease=True, name=f'Recall (Bunni) {version}')
    return release


class Promote(unittest.TestCase):
    def test_the_one_prepared_release(self):
        releases = [prepared()] + RELEASES
        self.assertEqual(fr.promote_check(releases)['tag_name'], 'v1.6.7-bunni.7')

    def test_refusals(self):
        with self.assertRaises(fr.Refusal):
            fr.promote_check(RELEASES)  # nothing prepared
        with self.assertRaises(fr.Refusal):
            fr.promote_check([prepared(), prepared('1.6.7-bunni.8')] + RELEASES)  # two: name one
        with self.assertRaises(fr.Refusal):
            fr.promote_check(RELEASES, 'v1.6.7-bunni.6')  # already live
        old = dict(prepared(), tag_name='v1.6.7-bunni.5', prerelease=True)
        with self.assertRaises(fr.Refusal):
            fr.promote_check([old] + RELEASES[:1], 'v1.6.7-bunni.5')  # not newer than the live latest
        pulled = dict(prepared(), name='[pulled] Recall (Bunni) 1.6.7.7')
        with self.assertRaises(fr.Refusal):
            fr.promote_check([pulled] + RELEASES, 'v1.6.7-bunni.7')
        self.assertEqual(fr.promote_check([pulled] + RELEASES, 'v1.6.7-bunni.7', confirmed=True)['tag_name'],
                         'v1.6.7-bunni.7')
        broken = prepared()
        broken['body'] = broken['body'].replace('## From Recall', 'From Recall')
        with self.assertRaises(fr.Refusal):
            fr.promote_check([broken] + RELEASES)


class Pull(unittest.TestCase):
    def test_latest_goes_back_to_the_one_below(self):
        release, previous = fr.pull_target(RELEASES)
        self.assertEqual((release['tag_name'], previous['tag_name']), ('v1.6.7-bunni.6', 'v1.6.7-bunni.5'))
        with self.assertRaises(fr.Refusal):
            fr.pull_target(RELEASES[-1:])

    def test_titles(self):
        release = {'name': 'Recall (Bunni) 1.6.7.6'}
        self.assertEqual(fr.title(release, True), '[pulled] Recall (Bunni) 1.6.7.6')
        self.assertEqual(fr.title({'name': '[pulled] Recall (Bunni) 1.6.7.6'}, False), 'Recall (Bunni) 1.6.7.6')


class Due(unittest.TestCase):
    def test_promote_at(self):
        timed = prepared(promote_at='2026-12-05T17:00:00Z')
        releases = [timed, prepared('1.6.7-bunni.8')] + RELEASES
        before = dt.datetime(2026, 12, 5, 16, 59, tzinfo=dt.timezone.utc)
        after = dt.datetime(2026, 12, 5, 17, 0, tzinfo=dt.timezone.utc)
        self.assertEqual(fr.due(releases, before), [])
        self.assertEqual([r['tag_name'] for r in fr.due(releases, after)], ['v1.6.7-bunni.7'])
        timed['name'] = '[pulled] x'
        self.assertEqual(fr.due(releases, after), [])


if __name__ == '__main__':
    unittest.main()

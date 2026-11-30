"""Choosing and fetching patch bases (scripts/fork_patches.py; updates-v2 spec 9.2).

The live releases of 2026-11-30 are the candidates; the generator and downloads are replaced, so nothing here needs a
Mac or the network.
"""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
import fork_patches as fpa  # noqa: E402

RELEASES = json.loads((ROOT/'tests/fixtures/fork/releases-2026-11-30.json').read_text())
TAGS = [{'name': f'v1.6.7-bunni{n}', 'merged': True, 'message': ''} for n in ('', '.2', '.3', '.4', '.5', '.6')]
ENGINE = fpa.ENGINE_167


def ledger(version, engine=ENGINE, leaf=fpa.LEAF, kind='fix'):
    return {'name': f'v{version}', 'merged': True,
            'message': f'kind={kind} urgent=0 quiet-since=1.6.7-bunni.6 urgent-below=- base=1.6.7 engine={engine} '
                       f'format=1 leaf={leaf}'}


def release(version):
    return {'tag_name': f'v{version}', 'draft': False, 'prerelease': False, 'assets': [
        {'name': f'Recall-{version}.dmg', 'size': 250_000_000, 'digest': 'sha256:' + hashlib.sha256(version.encode()).hexdigest(),
         'state': 'uploaded', 'browser_download_url': f'https://github.com/o/r/releases/download/v{version}/x.dmg'}]}


class Choose(unittest.TestCase):
    def test_today(self):
        chosen, skipped = fpa.choose(RELEASES, fpa.ledgers(TAGS), '1.6.7-bunni.7', ENGINE)
        self.assertEqual([c[0] for c in chosen], ['1.6.7-bunni.6', '1.6.7-bunni.5', '1.6.7-bunni.4'])
        self.assertEqual({s[0] for s in skipped}, {'1.6.7-bunni', '1.6.7-bunni.2', '1.6.7-bunni.3'})

    def test_practice_build_has_the_bases_of_its_release(self):
        self.assertEqual(fpa.choose(RELEASES, fpa.ledgers(TAGS), '1.6.7-bunni.7-dry.18', ENGINE),
                         fpa.choose(RELEASES, fpa.ledgers(TAGS), '1.6.7-bunni.7', ENGINE))
        self.assertTrue(fpa.choose(RELEASES, fpa.ledgers(TAGS), '1.6.7-bunni.7-dry.18', ENGINE)[0])

    def test_limits_and_always_included_bases(self):
        versions = [f'1.6.7-bunni.{n}' for n in range(7, 16)]
        releases = [release(v) for v in reversed(versions)] + RELEASES
        tags = TAGS + [ledger(v) for v in versions]
        chosen, skipped = fpa.choose(releases, fpa.ledgers(tags), '1.6.7-bunni.16', ENGINE)
        names = [c[0] for c in chosen]
        self.assertEqual(names[:6], [f'1.6.7-bunni.{n}' for n in range(15, 9, -1)])
        self.assertEqual(names[6:], ['1.6.7-bunni.5', '1.6.7-bunni.4'])
        self.assertIn('1.6.7-bunni.9', [s[0] for s in skipped])
        with mock.patch.object(fpa, 'ALWAYS_BASES_UNTIL', None):
            chosen, _ = fpa.choose(releases, fpa.ledgers(tags), '1.6.7-bunni.16', ENGINE)
            self.assertEqual(len(chosen), 6)

    def test_new_engine_and_other_certificate(self):
        tags = TAGS + [ledger('1.6.8-bunni', engine='f' * 64), ledger('1.6.8-bunni.2', engine='f' * 64, leaf='0' * 40)]
        releases = [release('1.6.8-bunni.2'), release('1.6.8-bunni')] + RELEASES
        chosen, skipped = fpa.choose(releases, fpa.ledgers(tags), '1.6.8-bunni.3', 'f' * 64)
        self.assertEqual([c[0] for c in chosen], ['1.6.8-bunni', '1.6.7-bunni.6', '1.6.7-bunni.5', '1.6.7-bunni.4'])
        self.assertIn(('1.6.8-bunni.2', 'signed with another certificate; its copies take the image'), skipped)

    def test_pre_releases_are_bases_and_practice_builds_are_not(self):
        releases = [dict(release('1.6.7-bunni.7'), prerelease=True), release('1.6.7-bunni.7-dry.4')] + RELEASES
        chosen, _ = fpa.choose(releases, fpa.ledgers(TAGS + [ledger('1.6.7-bunni.7')]), '1.6.7-bunni.8', ENGINE)
        self.assertEqual(chosen[0][0], '1.6.7-bunni.7')
        self.assertNotIn('1.6.7-bunni.7-dry.4', [c[0] for c in chosen])


class Make(unittest.TestCase):
    def test_fetch_cache_and_record(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            releases = [release('1.6.7-bunni.6'), release('1.6.7-bunni.5')]
            cache = folder/'cache'
            cache.mkdir()
            (cache/(hashlib.sha256(b'1.6.7-bunni.5').hexdigest() + '.dmg')).write_bytes(b'1.6.7-bunni.5')
            (cache/('0' * 64 + '.dmg')).write_bytes(b'stale')
            downloads, commands = [], []

            def download(command, check, capture_output):
                version = command[3][1:]
                downloads.append(version)
                Path(command[command.index('--dir') + 1], f'Recall-{version}.dmg').write_bytes(version.encode())

            def generator(command, check):
                commands.append(command)
                out = Path(command[command.index('--output') + 1])
                out.mkdir(parents=True)
                (out/'patches.json').write_text(json.dumps({'version': '1.6.7-bunni.7', 'patches': [
                    {'from': '1.6.7-bunni.6', 'to': '1.6.7-bunni.7', 'format': 1, 'file': 'x', 'bytes': 9}],
                    'skipped': [], 'bases': []}))

            with mock.patch.object(fpa.subprocess, 'run', side_effect=download):
                record = fpa.make(folder/'Recall-1.6.7-bunni.7.dmg', '1.6.7-bunni.7', {'engine_sha256': ENGINE},
                                  folder/'out', 'o/r', cache, fpa.LEAF, releases, TAGS, generator=generator)
            self.assertEqual(downloads, ['1.6.7-bunni.6'])  # .5 came from the cache
            self.assertEqual(commands[0].count('--base-image'), 2)
            self.assertEqual(sorted(p.name for p in cache.iterdir()),
                             sorted(hashlib.sha256(v.encode()).hexdigest() + '.dmg'
                                    for v in ('1.6.7-bunni.6', '1.6.7-bunni.5')))
            self.assertEqual(record['patches'][0]['from'], '1.6.7-bunni.6')
            self.assertEqual(json.loads((folder/'out/patches.json').read_text()), record)


if __name__ == '__main__':
    unittest.main()

"""The parts of the release build that run anywhere (scripts/fork_release.py; updates-v2 spec 4.4, 9.4, D.2).

The build itself needs a Mac; these tests pin the signed metadata, the file-mode rule and the engine checks.
"""
import hashlib
import os
from pathlib import Path
import plistlib
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
import fork_release as fr  # noqa: E402

LINE = {'en': ['Fixed the rank picture in matches']}
PLAN = {'run': True, 'kind': 'fix', 'urgent': False, 'announce': True, 'quiet_since': '1.6.7-bunni.6',
        'urgent_below': None, 'base': '1.6.7', 'version': '1.6.7-bunni.7', 'note': dict(LINE, ko=['랭크 그림 수정']),
        'engine_image': {'repo': 'ayyneya/recall-bnuy', 'tag': 'v1.6.7-bunni.6', 'asset': 'Recall-1.6.7-bunni.6.dmg',
                         'sha256': 'a' * 64, 'kind': 'fork'},
        'history': [{'version': '1.6.7-bunni.7', 'date': '2026-11-30', 'kind': 'fix', 'line': LINE,
                     'heading': {'en': 'Hotfix'}, 'announce': True},
                    {'version': '1.6.7-bunni.6', 'date': '2026-11-29', 'kind': 'big',
                     'line': {'en': ['Discord card update', 'Fixed wrong numbers on the card']}, 'heading': None}]}


class Metadata(unittest.TestCase):
    def test_keys(self):
        keys = fr.metadata(PLAN, 1764532800)
        plistlib.dumps(keys)  # every value is one a property list can hold (no None)
        self.assertEqual((keys['UpdateKind'], keys['UpdateUrgent'], keys['UpdateQuietSince'], keys['UpdateBase']),
                         ('fix', False, '1.6.7-bunni.6', '1.6.7'))
        self.assertNotIn('UpdateUrgentBelow', keys)
        self.assertEqual(keys['UpdateAnnounce'], 1)
        self.assertEqual(keys['BunniDeltaFormat'], 1)
        self.assertNotIn('UpdatePatchFormat', keys)
        self.assertEqual(keys['UpdateNotes'], {'en': LINE['en'], 'ko': ['랭크 그림 수정'], 'zh-Hans': LINE['en']})
        self.assertEqual(keys['UpdateHistory'][0]['heading'], {'en': 'Hotfix', 'ko': 'Hotfix', 'zh-Hans': 'Hotfix'})
        self.assertNotIn('heading', keys['UpdateHistory'][1])
        self.assertEqual(keys['UpdateHistory'][1]['line']['ko'], ['Discord card update', 'Fixed wrong numbers on the card'])

    def test_urgent(self):
        keys = fr.metadata(dict(PLAN, urgent=True, urgent_below='1.6.7-bunni.7', announce=False), 1)
        self.assertEqual((keys['UpdateUrgent'], keys['UpdateUrgentBelow']), (True, '1.6.7-bunni.7'))
        self.assertNotIn('UpdateAnnounce', keys)

    def test_bad_history_is_refused(self):
        for history in ([], PLAN['history'] * 7, [dict(PLAN['history'][0], date='')],
                        [dict(PLAN['history'][0], line={'en': ['x' * 121]})],
                        [dict(PLAN['history'][0], heading={'en': '<b>Hot</b>'})]):
            with self.subTest(history=len(history)), self.assertRaises(fr.BuildError):
                fr.metadata(dict(PLAN, history=history), 1)


class Modes(unittest.TestCase):
    def test_content_rule(self):
        with tempfile.TemporaryDirectory() as folder:
            app = Path(folder)/'App.app'
            (app/'Contents/MacOS').mkdir(parents=True)
            binary, script, data = app/'Contents/MacOS/Recall', app/'Contents/run.sh', app/'Contents/Info.plist'
            binary.write_bytes(b'\xcf\xfa\xed\xfe' + b'\0' * 12)
            script.write_text('#!/bin/sh\n')
            data.write_text('<plist/>')
            (app/'Contents/link').symlink_to('Info.plist')
            for path, mode in ((binary, 0o700), (script, 0o644), (data, 0o755), (app/'Contents', 0o700)):
                os.chmod(path, mode)
            self.assertEqual(fr.regular_modes(app), 4)
            self.assertEqual([oct(p.stat().st_mode & 0o777) for p in (binary, script, data, app/'Contents')],
                             ['0o755', '0o755', '0o644', '0o755'])
            self.assertEqual(fr.regular_modes(app), 0)


class Engine(unittest.TestCase):
    def test_archive_must_match_release_json(self):
        with tempfile.TemporaryDirectory() as folder:
            cache = Path(folder)
            good = b'the engine'
            other = b'the other engine'
            pins = {'runtime.tar.gz': hashlib.sha256(good).hexdigest(), 'runtime-rosetta.tar.gz': hashlib.sha256(other).hexdigest()}
            image = {'runtime.tar.gz': b'old', 'runtime-rosetta.tar.gz': other}
            asked = []

            def fetch(source, folder_out, names, team):
                asked.append(list(names))
                for name in names:
                    (Path(folder_out)/name).write_bytes(image[name])
            with mock.patch.object(fr, 'pinned_archives', return_value=pins), \
                    mock.patch.object(fr, 'ROOT', cache), \
                    mock.patch.object(fr, 'engine_from_image', side_effect=fetch):
                with self.assertRaises(fr.BuildError):
                    fr.engine(PLAN, cache/'c', None)
                # One engine in the cache: only the other is fetched, checked and then cached too.
                (cache/'c').mkdir(exist_ok=True)
                (cache/'c'/f'engine-{pins["runtime.tar.gz"]}.tar.gz').write_bytes(good)
                self.assertEqual(fr.engine(PLAN, cache/'c', None).read_bytes(), good)
                self.assertEqual((cache/'runtime/runtime-rosetta.tar.gz').read_bytes(), other)
                self.assertEqual(asked[1:], [['runtime-rosetta.tar.gz']])
                fr.engine(PLAN, cache/'c', None)
                self.assertEqual(len(asked), 2)

    def test_a_recall_follow_up_never_takes_an_engine_from_the_cache(self):
        with tempfile.TemporaryDirectory() as folder:
            pins = {'runtime.tar.gz': hashlib.sha256(b'engine').hexdigest()}
            (Path(folder)/f'engine-{pins["runtime.tar.gz"]}.tar.gz').write_bytes(b'engine')
            plan = dict(PLAN, engine_image=dict(PLAN['engine_image'], kind='recall'))

            def image(source, out, names, team):
                (Path(out)/'runtime.tar.gz').write_bytes(b'a newer engine')

            with mock.patch.object(fr, 'pinned_archives', return_value=pins), mock.patch.object(fr, 'ROOT', Path(folder)), \
                    mock.patch.object(fr, 'engine_from_image', side_effect=image), self.assertRaises(fr.BuildError):
                fr.engine(plan, folder, 'ABCDE12345')

    def test_release_json_pins_both_engines(self):
        pins = fr.pinned_archives()
        self.assertEqual(next(iter(pins)), 'runtime.tar.gz')
        self.assertEqual(pins['runtime.tar.gz'], fr.pinned_engine())
        self.assertIn('runtime-rosetta.tar.gz', pins)

    def test_recall_image_needs_the_team(self):
        source = dict(PLAN['engine_image'], kind='recall', repo='AsherJN/recall')
        with self.assertRaises(fr.BuildError):
            fr.engine_from_image(source, '/nonexistent', [], '')
        with self.assertRaises(fr.BuildError):
            fr.engine_from_image(dict(source, sha256=None), '/nonexistent', [], 'ABCDE12345')



class Entitlements(unittest.TestCase):
    def test_same_fingerprint_as_a_signed_base(self):
        # fork_delta reads a base's entitlements back from its signature; a build must hash them the same way.
        import fork_delta
        sys.path.insert(0, str(ROOT/'scripts'))
        from build_native_app import ENTITLEMENTS
        signed = plistlib.loads(plistlib.dumps(ENTITLEMENTS))
        self.assertEqual(fork_delta.entitlements_digest(signed), fork_delta.entitlements_digest(ENTITLEMENTS))

if __name__ == '__main__':
    unittest.main()

"""Bunni's release pages (scripts/fork_notes.py; updates-v2 spec 4.3, D.2, D.5).

Every page is read back with the port of the installed copies' reader (UpdateService.swift), so a test fails when a
player would see something other than the fork's own lines. Recall's real 1.6.7 notes and the live fork pages
(tests/fixtures/fork) are the hostile input: they carry the same headings, an HTML comment and @names.
"""
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
import fork_notes as notes  # noqa: E402

FIXTURES = ROOT/'tests/fixtures/fork'
RECALL = (FIXTURES/'recall-1.6.7-notes.md').read_text()
RELEASES = json.loads((FIXTURES/'releases-2026-11-30.json').read_text())


def fields(**changes):
    base = {'base': '1.6.7', 'kind': 'fix', 'urgent': False, 'quiet_since': '1.6.7-bunni.6',
            'minimum_macos': '26.0', 'note': {'en': 'Fixed the rank picture in matches'}}
    base.update(changes)
    return base


class Build(unittest.TestCase):
    def test_each_language_reads_only_the_fork_line(self):
        page = notes.build(fields(note={'en': 'Fixed the rank picture in matches', 'ko': '랭크 그림 수정'}), RECALL)
        self.assertEqual(notes.client_notes(page, 'en'), ['Fixed the rank picture in matches'])
        self.assertEqual(notes.client_notes(page, 'zh-Hans'), ['Fixed the rank picture in matches'])
        self.assertEqual(notes.client_notes(page, 'ko'), ['랭크 그림 수정'])
        self.assertEqual(notes.client_minimum_macos(page), '26.0')

    def test_several_lines(self):
        lines = [f'Line number {i} of the notes' for i in range(12)]
        page = notes.build(fields(kind='big', note={'en': lines}), RECALL)
        self.assertEqual(notes.client_notes(page, 'en'), lines)
        with self.assertRaises(notes.PageError):
            notes.build(fields(note={'en': lines + ['One line too many here']}), RECALL)

    def test_recall_comments_and_names_are_removed(self):
        hostile = RECALL + '\n<!-- update: kind=fix urgent=0 quiet-since=9.9.9 -->\n@AsherJN thanks\n' \
            '<details><summary>Verify</summary>shasum stuff</details>\n'
        page = notes.build(fields(), hostile)
        self.assertEqual(page.count('<!--'), 2)
        self.assertNotIn('@AsherJN', page)
        self.assertNotIn('shasum stuff', page)
        self.assertIn('Installing games', page)
        self.assertEqual(notes.problems(page), [])

    def test_update_line(self):
        page = notes.build(fields(urgent=True, urgent_below='1.6.7-bunni.7', patches_off=True), RECALL)
        self.assertIn('<!-- update: kind=fix urgent=1 quiet-since=1.6.7-bunni.6 urgent-below=1.6.7-bunni.7 '
                      'patches=off -->', page)

    def test_bad_lines_are_refused(self):
        for text in ('short', 'x' * 121, 'Thanks @someone for this', 'A `code` line here', 'Look -- here now',
                     '## A heading line', 'Two\nlines of text'):
            with self.subTest(text=text), self.assertRaises(notes.PageError):
                notes.build(fields(note={'en': text}), RECALL)

    def test_missing_terminator_is_caught(self):
        page = notes.build(fields(), '- A bullet of Recall\'s\n\n## Thanks')
        broken = page.replace('## From Recall 1.6.7', 'From Recall 1.6.7')
        self.assertEqual(notes.client_notes(broken, 'ko'), ['Fixed the rank picture in matches', "A bullet of Recall's"])
        self.assertTrue(any('From Recall' in p for p in notes.problems(broken)))

    def test_second_update_comment_is_caught(self):
        page = notes.build(fields(), RECALL)
        broken = page.replace('## What\'s new', '<!-- update: kind=big urgent=0 quiet-since=x -->\n\n## What\'s new', 1)
        self.assertTrue(notes.problems(broken))


class Parse(unittest.TestCase):
    def test_round_trip(self):
        page = notes.build(fields(known_issue={'en': 'The theme editor can close by itself.'},
                                  heading={'en': 'Hotfix'}, promote_at='2026-12-05T17:00:00Z'), RECALL)
        read = notes.parse(page)
        self.assertFalse(read['legacy'])
        self.assertEqual((read['kind'], read['quiet_since'], read['base'], read['minimum_macos']),
                         ('fix', '1.6.7-bunni.6', '1.6.7', '26.0'))
        self.assertEqual(read['note']['zh'], ['Fixed the rank picture in matches'])
        self.assertEqual(read['heading'], {'en': 'Hotfix', 'zh': 'Hotfix', 'ko': 'Hotfix'})
        self.assertEqual(read['known_issue']['ko'], 'The theme editor can close by itself.')
        self.assertEqual(read['promote_at'], '2026-12-05T17:00:00Z')

    def test_live_pages_are_legacy(self):
        for release in RELEASES:
            with self.subTest(release=release['tag_name']):
                read = notes.parse(release['body'])
                self.assertTrue(read['legacy'])
                self.assertEqual(read['note']['zh'], [])  # Recall's 更新内容 is not the fork's
                self.assertEqual(notes.problems(release['body']), [])


class Edit(unittest.TestCase):
    def test_recall_section_is_kept_byte_for_byte(self):
        page = notes.build(fields(), RECALL)
        before = notes.parse(page)['recall_notes']
        changed = notes.edit(page, note=['Fixed the rank picture for real'], known_issue='Known problem here.')
        self.assertEqual(notes.parse(changed)['recall_notes'], before)
        self.assertEqual(notes.client_notes(changed, 'ko'), ['Fixed the rank picture for real'])
        cleared = notes.edit(changed, clear_known_issue=True)
        self.assertIsNone(notes.parse(cleared)['known_issue'])
        self.assertEqual(notes.parse(cleared)['kind'], 'fix')

    def test_legacy_page_gets_its_own_chinese_and_korean(self):
        body = RELEASES[0]['body']
        changed = notes.edit(body, note_ko=['디스코드 카드 업데이트'])
        self.assertEqual(notes.client_notes(changed, 'ko'), ['디스코드 카드 업데이트'])
        self.assertEqual(notes.client_notes(changed, 'zh-Hans'), notes.client_notes(body, 'en'))
        self.assertEqual(notes.client_notes(changed, 'en'), notes.client_notes(body, 'en'))
        self.assertIn('Installing games', changed)
        with self.assertRaises(notes.PageError):
            notes.edit(body, known_issue='Something is wrong here.')


if __name__ == '__main__':
    unittest.main()

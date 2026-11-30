"""The release menu (scripts/bunni.py): keys, the pretend run of --demo, and every screen drawn at a few sizes.

Nothing here starts a command or reaches GitHub: commands are replaced by a stub that has already finished.
"""
import importlib.util
from pathlib import Path
import re
import sys
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
_argv = sys.argv
sys.argv = ['bunni.py', '--demo']
spec = importlib.util.spec_from_file_location('bunni', ROOT/'scripts/bunni.py')
bunni = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bunni)
sys.argv = _argv
ANSI = re.compile(r'\x1b\[[0-9;?]*[A-Za-z]|\x1b\]8;;[^\x1b]*\x1b\\')


PLAN = {'run': True, 'kind': 'small', 'real_version': '1.6.7-bunni.7', 'base': '1.6.7', 'prepare': True,
        'reference': {'version': 'v1.6.7-bunni.6'}, 'bases': ['v1.6.7-bunni.5', 'v1.6.7-bunni.6'],
        'quiet_since': 'v1.6.7-bunni.4', 'note': {'en': ['Fixed the theme editor']},
        'commits': [f'abc{i:04d} Change number {i}' for i in range(9)], 'warnings': ['A warning to read']}


class Finished:
    """Stands in for fork_ship.sh commands that already printed their lines."""

    def __init__(self, commands, answer, wake):
        if commands and isinstance(commands[0], str):
            commands = [commands]
        self.commands, self.args, self.run_id, self.rc = commands, commands[0] if commands else [], None, 0
        self.lines = [f'pretend output of {" ".join(c)}' for c in commands] + ['Version   1.6.7-bunni.7']

    def plan(self):
        return PLAN

    def stop(self):
        pass


class Keys(unittest.TestCase):
    def test_keys(self):
        self.assertEqual(bunni.parse_keys('\x1b[A\x1b[Bq\r\x7f'), ['up', 'down', 'text:q', 'enter', 'backspace'])
        self.assertEqual(bunni.parse_keys('\x1b'), ['esc'])
        self.assertEqual(bunni.parse_keys('\x1b[I\x1b[O'), ['focus-in', 'focus-out'])
        self.assertEqual(bunni.parse_keys('\x1b[200~two\nlines\x1b[201~'), ['text:two lines'])
        self.assertEqual(bunni.parse_keys('\x1b[1;5C'), [])  # unknown sequences are dropped whole
        self.assertEqual(bunni.as_command('text:q'), 'q')
        self.assertEqual(bunni.as_command('text:ab'), 'text:ab')

    def test_versions(self):
        self.assertEqual(bunni.players_version('v1.6.7-bunni.6'), '1.6.7.6')
        self.assertEqual(bunni.players_version('v1.6.8-bunni'), '1.6.8')
        self.assertEqual(bunni.players_version('dry-3'), 'dry-3')


class DemoRun(unittest.TestCase):
    def test_goes_through(self):
        start = time.time()
        last = -1.0
        for seconds in range(0, 80, 2):
            run, jobs = bunni.demo_run(start - seconds, 'small', False)
            progress = bunni.run_progress(jobs)
            self.assertGreaterEqual(progress + 1e-9, last)
            last = progress
        self.assertEqual((run['status'], run['conclusion']), ('completed', 'success'))
        self.assertAlmostEqual(last, 1.0)

    def test_fails_at_signing(self):
        run, jobs = bunni.demo_run(time.time() - 200, 'small', True)
        self.assertEqual(run['conclusion'], 'failure')
        self.assertEqual(jobs[-1]['name'], 'sign')
        self.assertEqual(jobs[-1]['conclusion'], 'cancelled')


class Screens(unittest.TestCase):
    def setUp(self):
        self.real_job = bunni.Job
        bunni.Job = Finished
        self.app = bunni.App()
        s = self.app.store
        s.live, s.prepared, s.pulled = bunni.demo_releases()
        s.active = {'id': 1, 'created_at': bunni.stamp(60)}
        s.loaded, s.branch = True, 'bnuy'

    def tearDown(self):
        bunni.Job = self.real_job

    def screens(self):
        app = self.app
        run = bunni.Run(app, 'Practice run', ['try', 'small', 'Fixed it'])
        run.run_id = '0'
        run.run, run.jobs = bunni.demo_run(time.time() - 200, 'small', False)
        run.ended = 0.0
        broken = bunni.Run(app, 'Release', ['small', 'oops'])
        broken.run_id = '0'
        broken.run, broken.jobs = bunni.demo_run(time.time() - 200, 'small', True)
        notes = self.notes()
        notes.lines['en'].append('A second line that is a good deal longer than the first one, to wrap')
        notes.issue = 'Theme editor can close. Fix soon.'
        return [bunni.Menu(app), bunni.Kinds(app, True), bunni.Kinds(app, False),
                bunni.Edit(app, 'The line players read', 'hint', print, lo=8, hi=120, preview=True),
                bunni.Edit(app, 'English line 1', 'hint', print, text='Fixed the theme editor ' * 4, lo=8, hi=120),
                bunni.Options(app, 'small', 'Fixed it', False),
                bunni.Review(app, 'small', 'Fixed it', False, True, False),
                bunni.Review(app, 'recall', '', True, False, False), run, broken,
                bunni.Status(app), notes, bunni.SaveNotes(app, notes),
                bunni.Output(app, 'Saving', [['note', 'x'], ['issue', '--clear']], ''),
                bunni.Confirm(app, 'Take 1.6.7.6 back', 'pull', 'It stops being offered. ' * 6, ['pull'], ''),
                bunni.Choose(app, 'Which one?', [('a', 'first'), ('b', 'second')], print),
                bunni.Message(app, 'Nothing to let out', 'There is no prepared release right now.')]

    def notes(self):
        notes = bunni.Notes(self.app, self.app.store.live)
        for _ in range(200):
            if notes.loaded or notes.error:
                break
            time.sleep(0.01)
        self.assertTrue(notes.loaded, notes.error)
        return notes

    def test_every_screen_draws(self):
        for w, h in ((62, 22), (100, 32), (180, 50)):
            for screen in self.screens():
                for t in (0.0, 1.7, 9.3):
                    g = bunni.Grid(w, h)
                    screen.tick()
                    screen.draw(g, t)
                    bunni.wipe(g, 0.1)
                    for y in range(h):
                        row = ANSI.sub('', g.row(y))
                        self.assertEqual(bunni.width(row), w, f'{type(screen).__name__} row {y} at {w}x{h}')

    def test_keys_move_through_a_release(self):
        app = self.app
        app.push(bunni.Menu(app))
        app.handle('enter')  # the first item is the running release
        self.assertIsInstance(app.stack[-1], bunni.Run)
        app.handle('esc')
        app.handle('down')
        app.handle('enter')
        self.assertIsInstance(app.stack[-1], bunni.Kinds)
        app.handle('enter')
        self.assertIsInstance(app.stack[-1], bunni.Edit)
        for ch in 'Fixed the theme editor':
            app.handle('text:' + ch)
        app.handle('enter')
        self.assertIsInstance(app.stack[-1], bunni.Options)
        app.handle('text: ')
        app.handle('enter')
        review = app.stack[-1]
        self.assertIsInstance(review, bunni.Review)
        self.assertEqual(review.flags, ['--prepare'])
        app.handle('enter')  # nothing typed yet: nothing starts
        self.assertIs(app.stack[-1], review)
        for ch in 'release':
            app.handle('text:' + ch)
        app.handle('enter')
        run = app.stack[-1]
        self.assertIsInstance(run, bunni.Run)
        self.assertEqual(run.job.args, ['small', 'Fixed the theme editor', '--prepare'])

    def test_editor_keeps_the_old_text(self):
        edit = bunni.Edit(self.app, 'English line 1', '', print, text='Fixed the theme editor', lo=2, hi=120)
        self.assertEqual(edit.text, 'Fixed the theme editor')
        edit.key('home')
        edit.key('word-right')
        edit.key('text:X')
        self.assertEqual(edit.text, 'Fixed Xthe theme editor')
        edit.key('ctrl-k')
        self.assertEqual(edit.text, 'Fixed X')

    def test_notes_save_every_language(self):
        notes = self.notes()
        self.assertTrue(notes.lines['en'])
        app = self.app
        app.push(bunni.Menu(app))
        app.push(notes)
        notes.key('a')
        edit = app.stack[-1]
        self.assertIsInstance(edit, bunni.Edit)
        for ch in 'Faster card':
            edit.key('text:' + ch)
        edit.key('enter')
        self.assertIs(app.stack[-1], notes)
        self.assertIn('Faster card', notes.lines['en'])
        notes.key('tab')
        notes.key('a')
        for ch in '更快的卡片':
            app.stack[-1].key('text:' + ch)
        app.stack[-1].key('enter')
        self.assertEqual(notes.lines['zh'], ['更快的卡片'])
        notes.key('s')
        save = app.stack[-1]
        self.assertIsInstance(save, bunni.SaveNotes)
        cmds = save.commands()
        self.assertEqual(cmds[0][:2], ['note', 'v1.6.7-bunni.6'])
        self.assertIn('--line', cmds[0])
        self.assertIn('--zh-line', cmds[0])
        self.assertIn('Faster card', cmds[0])


if __name__ == '__main__':
    unittest.main()

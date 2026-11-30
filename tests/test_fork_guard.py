"""The guard between a merge and a build (scripts/fork_guard.py, tests/update_trust_pins.py; spec 3.2, 10.3).

A throwaway git repository holds copies of the pinned files; each candidate commit breaks one rule.
"""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
sys.path.insert(0, str(ROOT/'tests'))
import fork_guard as guard  # noqa: E402
import update_trust_pins as pins  # noqa: E402


def git(root, *args):
    return subprocess.run(['git', '-C', str(root), *args], check=True, capture_output=True, text=True).stdout.strip()


class Guard(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.root = Path(self.folder.name)
        git(self.root, 'init', '-q', '-b', 'main')
        git(self.root, 'config', 'user.email', 'test@example.com')
        git(self.root, 'config', 'user.name', 'test')
        for name in guard.PINNED_FILES + ['tests/update_trust_pins.py', 'scripts/fork_notes.py', 'app/Sources/Other.swift']:
            target = self.root/name
            target.parent.mkdir(parents=True, exist_ok=True)
            source = ROOT/name
            if source.exists():
                shutil.copy2(source, target)
            else:
                target.write_text('// other\n')
        self.trusted = self.commit('trusted')

    def tearDown(self):
        self.folder.cleanup()

    def commit(self, message):
        git(self.root, 'add', '-A')
        git(self.root, 'commit', '-q', '--allow-empty', '-m', message)
        return git(self.root, 'rev-parse', 'HEAD')

    def change(self, name, old=None, new='// changed\n'):
        path = self.root/name
        path.parent.mkdir(parents=True, exist_ok=True)
        if old is None:
            path.write_text((path.read_text() if path.exists() else '') + new)
        else:
            text = path.read_text()
            self.assertIn(old, text)
            path.write_text(text.replace(old, new))
        return self.commit(f'change {name}')

    def test_today_passes_the_pins(self):
        self.assertEqual(pins.problems(ROOT), [])

    def test_ordinary_merge_is_approved(self):
        candidate = self.change('app/Sources/Other.swift')
        self.assertEqual(guard.check(self.root, self.trusted, candidate), [])
        self.assertEqual(guard.check(self.root, self.trusted, self.trusted), [])

    def test_protected_file(self):
        candidate = self.change('scripts/fork_notes.py', new='# changed\n')
        self.assertEqual(guard.check(self.root, self.trusted, candidate), ['changes a protected file: scripts/fork_notes.py'])

    def test_pinned_line(self):
        candidate = self.change('app/Sources/UpdateService.swift', 'certificate leaf = H', 'anchor apple generic or certificate leaf = H')
        found = guard.check(self.root, self.trusted, candidate)
        self.assertTrue(found and all(f.startswith('pin:') for f in found), found)

    def test_standard_library_name(self):
        candidate = self.change('scripts/json.py', new='print("hi")\n')
        self.assertEqual(guard.check(self.root, self.trusted, candidate),
                         ['scripts/json.py has the name of a Python standard-library module'])

    def test_not_a_descendant(self):
        git(self.root, 'checkout', '-q', '--orphan', 'other')
        other = self.commit('unrelated')
        self.assertEqual(len(guard.check(self.root, self.trusted, other)), 1)


if __name__ == '__main__':
    unittest.main()

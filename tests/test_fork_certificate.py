"""The certificate script never makes or uploads a certificate by accident (scripts/fork_certificate.sh; spec 9.5).

`gh` and `security` are stubs that log what they are asked; HOME, the certificate paths and the repository name are
throwaway values, so nothing here can reach the real secrets or keychain. openssl is the real one, used only to make
a throwaway certificate in a temporary folder.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT/'scripts/fork_certificate.sh'

GH = r'''#!/usr/bin/env python3
import json, os, sys
with open(os.environ['STUB_LOG'], 'a') as log:
    log.write(json.dumps(['gh'] + sys.argv[1:]) + '\n')
if sys.argv[1:3] == ['secret', 'list'] and os.environ.get('STUB_HAS_SECRET') == '1':
    print('FORK_CERT_P12')
if sys.argv[1:3] == ['secret', 'set']:
    sys.stdin.read()
'''
SECURITY = r'''#!/usr/bin/env python3
import json, os, sys
with open(os.environ['STUB_LOG'], 'a') as log:
    log.write(json.dumps(['security'] + sys.argv[1:]) + '\n')
if sys.argv[1] == 'find-generic-password':
    print(os.environ.get('STUB_PASSWORD', ''))
'''


@unittest.skipUnless(shutil.which('openssl') and shutil.which('shasum'), 'needs openssl and shasum')
class Certificate(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        folder = Path(self.folder.name)
        (folder/'bin').mkdir()
        for name, body in (('gh', GH), ('security', SECURITY)):
            (folder/'bin'/name).write_text(body)
            (folder/'bin'/name).chmod(0o755)
        self.kept = folder/'home/.recalldiscord-certificate.p12'
        self.kept.parent.mkdir()
        self.log = folder/'log'
        self.env = dict(os.environ, PATH=f'{folder/"bin"}:{os.environ["PATH"]}', HOME=str(folder/'home'),
                        USER='test', STUB_LOG=str(self.log), FORK_REPO='example/not-a-repo',
                        FORK_CERT_FILE=str(self.kept), FORK_CERT_SPARE=str(folder/'home/spare.p12'))

    def tearDown(self):
        self.folder.cleanup()

    def run_script(self, *args, answer='', **env):
        return subprocess.run(['bash', str(SCRIPT), *args], env=dict(self.env, **env), input=answer,
                              capture_output=True, text=True, timeout=120)

    def calls(self):
        return [json.loads(line) for line in self.log.read_text().splitlines()] if self.log.exists() else []

    def uploads(self):
        return [c for c in self.calls() if c[:3] == ['gh', 'secret', 'set']]

    def throwaway(self, password='pw'):
        folder = Path(self.folder.name)
        subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1', '-subj', '/CN=Test',
                        '-keyout', str(folder/'key'), '-out', str(folder/'cert')], check=True, capture_output=True)
        export = ['openssl', 'pkcs12', '-export', '-inkey', str(folder/'key'), '-in', str(folder/'cert'),
                  '-out', str(self.kept), '-passout', f'pass:{password}']
        if subprocess.run(export, capture_output=True).returncode != 0:
            subprocess.run(export[:3] + ['-legacy'] + export[3:], check=True, capture_output=True)

    def test_no_argument_changes_nothing(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0)
        self.assertIn('No certificate file on this Mac', result.stdout)
        self.assertEqual(self.uploads(), [])
        self.assertFalse(self.kept.exists())

    def test_missing_file_never_makes_a_new_one(self):
        for args in (('--environment', 'signing'), ('--new', '--rotate')):
            result = self.run_script(*args, answer='rotate\n', STUB_HAS_SECRET='1')
            self.assertEqual(result.returncode, 1, args)
            self.assertIn('will not make a new one', result.stderr)
        result = self.run_script('--new', STUB_HAS_SECRET='1')
        self.assertIn('needs --new --rotate', result.stderr)
        self.assertFalse(self.kept.exists())
        self.assertEqual(self.uploads(), [])

    def test_wrong_leaf_is_not_uploaded(self):
        self.throwaway()
        result = self.run_script('--environment', 'signing', STUB_PASSWORD='pw')
        self.assertEqual(result.returncode, 1)
        self.assertIn('not the pinned', result.stderr)
        self.assertEqual(self.uploads(), [])

    def test_rotate_needs_the_typed_word(self):
        self.throwaway()
        before = self.kept.read_bytes()
        result = self.run_script('--new', '--rotate', answer='no\n', STUB_HAS_SECRET='1', STUB_PASSWORD='pw')
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.kept.read_bytes(), before)
        self.assertEqual(self.uploads(), [])

    def test_unknown_option(self):
        self.assertEqual(self.run_script('--make-me-one').returncode, 1)
        self.assertEqual(self.uploads(), [])


if __name__ == '__main__':
    unittest.main()

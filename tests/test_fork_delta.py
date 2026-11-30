"""Bunni's update patches (scripts/fork_delta.py, scripts/fork_delta.c; docs/bunni-delta-updates-spec.md, 11.2).

Synthetic base and target bundles are made in a temporary folder (the source audit allows no binary fixtures): a patch
is made, applied by the Python verifier and, when BUNNI_DELTA_HARNESS names the Swift test program (fork_check.sh sets
it), by the app's own applier, and the result must equal the target in bytes, modes and link targets. Corrupt patches
and changed bases must be refused without leaving anything behind. Needs a C compiler with zlib (and liblzma off
macOS); skipped without one. The hooks in Recall's files are checked too, by reading them.
"""
import concurrent.futures
import hashlib
import io
import json
import os
from pathlib import Path
import random
import re
import shutil
import socket
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zlib

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/'scripts'))
import fork_delta as fd  # noqa: E402

SOURCES = ROOT/'app/Sources'
SWIFT_TESTS = ROOT/'tests/BunniDeltaTests.swift'


def tool_works():
    try:
        fd.tool()
        return True
    except (subprocess.CalledProcessError, OSError):
        return False


TOOL = tool_works()
needs_tool = unittest.skipUnless(TOOL, 'needs a C compiler with zlib (and liblzma off macOS)')


def plist(version, identifier='org.example.bunni', extra=''):
    return ('<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>CFBundleIdentifier</key>'
            f'<string>{identifier}</string><key>CFBundleShortVersionString</key><string>{version}</string>{extra}'
            '</dict></plist>\n').encode()


def build(root, files, links=(), executables=()):
    root = Path(root)
    for path, data in files.items():
        p = root/path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
        os.chmod(p, 0o755 if path in executables else 0o644)
    for path, target in links:
        p = root/path
        p.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(target, p)
    return root


def archive(members, name):
    """A Python-style engine archive (tarfile, compresslevel=3), as Recall's build makes it."""
    buffer = io.BytesIO()
    with tarfile.open(name, 'w:gz', compresslevel=3, fileobj=buffer) as tar:
        for member, data in members:
            info = tarfile.TarInfo(member)
            info.size, info.mtime, info.mode = len(data), 1_700_000_000, 0o644
            tar.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


def bundles(folder):
    """A base and a target app that differ in every way a release can."""
    rng = random.Random(7)
    binary = rng.randbytes(2 << 20)
    shifted = bytearray(binary[:500_000] + rng.randbytes(1000) + binary[500_000:])
    for i in range(0, len(shifted), 65_536):
        shifted[i] ^= 0x5a
    engine_a, engine_c = rng.randbytes(1_200_000), rng.randbytes(300_000)
    text = ''.join(f'line {i} of the engine\n' for i in range(20_000)).encode()
    old_engine = archive([('engine/a.bin', engine_a), ('engine/b.txt', text), ('engine/c.bin', engine_c),
                          ('engine/runtime.json', b'{"version":"1"}')], 'engine-1.tar')
    new_engine = archive([('engine/a.bin', engine_a), ('engine/b.txt', text.replace(b'line 77 ', b'line 77+')),
                          ('engine/d.bin', rng.randbytes(50_000)), ('engine/runtime.json', b'{"version":"2"}')],
                         'engine-2.tar')
    common = {'Contents/_CodeSignature/CodeResources': b'<plist>sealed</plist>\n', 'Contents/Resources/Wordmark.png': rng.randbytes(9000)}
    base = build(Path(folder)/'Base.app', {
        **common,
        'Contents/Info.plist': plist('1.6.7-bunni.2'),
        'Contents/MacOS/Recall': binary,
        'Contents/Resources/notes.txt': b'old notes\n' * 50,
        'Contents/Resources/gone.txt': b'removed in the target\n',
        'Contents/Resources/old place/moved.bin': rng.randbytes(5000),
        'Contents/Helpers/tool': b'#!/bin/sh\necho old\n',
        'Contents/Resources/script.sh': b'#!/bin/sh\necho hi\n',
        'Contents/Resources/engine.tar.gz': old_engine,
    }, executables={'Contents/MacOS/Recall', 'Contents/Helpers/tool'})
    moved = (base/'Contents/Resources/old place/moved.bin').read_bytes()
    target = build(Path(folder)/'Target.app', {
        **common,
        'Contents/Info.plist': plist('1.6.7-bunni.3'),
        'Contents/MacOS/Recall': bytes(shifted),
        'Contents/Resources/notes.txt': b'old notes\n' * 25 + b'new notes\n' * 26,
        'Contents/Resources/new place/moved.bin': moved,
        'Contents/Resources/AppIcon.png': rng.randbytes(20_000),
        'Contents/Resources/empty': b'',
        'Contents/Helpers/tool': b'#!/bin/sh\necho old\n',
        'Contents/Resources/script.sh': b'#!/bin/sh\necho hi\n',
        'Contents/Resources/engine.tar.gz': new_engine,
    }, links=[('Contents/Resources/latest', 'new place/moved.bin')],
        executables={'Contents/MacOS/Recall', 'Contents/Resources/script.sh'})
    return base, target


def entries(header):
    return {e['path']: e for e in header['entries']}


def harness():
    return os.environ.get('BUNNI_DELTA_HARNESS')


@needs_tool
class Roundtrip(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.folder = tempfile.mkdtemp(prefix='fork-delta-test-')
        cls.base, cls.target = bundles(cls.folder)
        cls.patch = Path(cls.folder)/'p.delta1'
        cls.header = fd.make_patch(cls.base, cls.target, cls.patch)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.folder, ignore_errors=True)

    def fresh(self, name):
        out = Path(self.folder)/name
        shutil.rmtree(out, ignore_errors=True)
        return out

    def test_python_applier_reproduces_the_target(self):
        out = self.fresh('python.app')
        fd.apply_patch(self.base, self.patch, out)
        self.assertEqual(fd.same_tree(out, self.target), [])
        self.assertTrue(os.access(out/'Contents/Resources/script.sh', os.X_OK))
        self.assertFalse(os.access(out/'Contents/Helpers/tool', os.X_OK))
        self.assertEqual(os.readlink(out/'Contents/Resources/latest'), 'new place/moved.bin')

    def test_what_the_patch_holds(self):
        e = entries(self.header)
        self.assertEqual(e['Contents/Resources/new place/moved.bin']['source'], 'keep')
        self.assertEqual(e['Contents/Resources/new place/moved.bin']['base']['path'], 'Contents/Resources/old place/moved.bin')
        self.assertEqual(e['Contents/Resources/Wordmark.png']['source'], 'keep')
        self.assertNotIn('base', e['Contents/Resources/Wordmark.png'])
        self.assertEqual(e['Contents/MacOS/Recall']['source'], 'patch')
        self.assertEqual(e['Contents/Resources/engine.tar.gz']['gzip']['level'], 3)
        self.assertEqual(e['Contents/Resources/AppIcon.png']['source'], 'new')
        self.assertEqual(e['Contents/Resources/empty']['source'], 'new')
        self.assertEqual(e['Contents/Resources/latest']['type'], 'link')
        self.assertNotIn('Contents/Resources/gone.txt', e)
        self.assertTrue(e['Contents/Resources/script.sh'].get('executable'))
        self.assertEqual(self.header['generator'], fd.GENERATOR)
        total = sum(f.stat().st_size for f in self.target.rglob('*') if f.is_file() and not f.is_symlink())
        self.assertLess(self.patch.stat().st_size, total / 5)
        self.assertEqual(fd.show(self.patch), self.header)

    def test_swift_applier_reproduces_the_target(self):
        program = harness()
        if not program:
            self.skipTest('BUNNI_DELTA_HARNESS is not set (fork_check.sh sets it on the Mac)')
        self.assertTrue(Path(program).exists(), program)
        out = self.fresh('swift.app')
        subprocess.run([program, 'apply', str(self.base), str(self.patch), str(out)], check=True)
        self.assertEqual(fd.same_tree(out, self.target), [])

    def test_a_changed_base_is_refused(self):
        changed = self.fresh('changed-base.app')
        shutil.copytree(self.base, changed, symlinks=True)
        with open(changed/'Contents/MacOS/Recall', 'ab') as file:
            file.write(b'!')
        out = self.fresh('from-changed.app')
        with self.assertRaises(fd.DeltaError) as caught:
            fd.apply_patch(changed, self.patch, out)
        self.assertEqual(caught.exception.code, 'delta_base_mismatch')
        self.assertFalse(out.exists())
        # A kept file of the same size but other bytes is caught after the copy.
        (changed/'Contents/MacOS/Recall').write_bytes((self.base/'Contents/MacOS/Recall').read_bytes())
        os.chmod(changed/'Contents/MacOS/Recall', 0o755)
        word = changed/'Contents/Resources/Wordmark.png'
        data = bytearray(word.read_bytes())
        data[0] ^= 1
        word.write_bytes(bytes(data))
        with self.assertRaises(fd.DeltaError) as caught:
            fd.apply_patch(changed, self.patch, out)
        self.assertEqual(caught.exception.code, 'delta_base_mismatch')
        self.assertFalse(out.exists())
        # A base file that became a symlink is not a base file.
        (changed/'Contents/Resources/Wordmark.png').unlink()
        os.symlink('notes.txt', changed/'Contents/Resources/Wordmark.png')
        with self.assertRaises(fd.DeltaError):
            fd.apply_patch(changed, self.patch, out)
        self.assertFalse(out.exists())

    def test_a_damaged_patch_is_refused(self):
        data = self.patch.read_bytes()
        cases = {'flipped': data[:len(data) // 2] + bytes([data[len(data) // 2] ^ 0x40]) + data[len(data) // 2 + 1:],
                 'truncated': data[:len(data) - 40], 'magic': b'BUNNIDELTA2\n' + data[12:], 'empty': b''}
        for name, damaged in cases.items():
            with self.subTest(name):
                broken, out = Path(self.folder)/f'{name}.delta1', self.fresh(f'{name}.app')
                broken.write_bytes(damaged)
                with self.assertRaises(fd.DeltaError):
                    fd.apply_patch(self.base, broken, out)
                self.assertFalse(out.exists())

    def test_without_the_gzip_rewrap(self):
        patch = Path(self.folder)/'plain.delta1'
        header = fd.make_patch(self.base, self.target, patch, gzip_wrap=False)
        e = entries(header)['Contents/Resources/engine.tar.gz']
        self.assertNotIn('gzip', e)
        out = self.fresh('plain.app')
        fd.apply_patch(self.base, patch, out)
        self.assertEqual(fd.same_tree(out, self.target), [])

    def test_the_diff_limit(self):
        saved = fd.DIFF_LIMIT
        fd.DIFF_LIMIT = 1 << 20
        try:
            patch = Path(self.folder)/'limited.delta1'
            header = fd.make_patch(self.base, self.target, patch)
        finally:
            fd.DIFF_LIMIT = saved
        e = entries(header)
        self.assertEqual(e['Contents/MacOS/Recall']['source'], 'new')
        self.assertIn('gzip', e['Contents/Resources/engine.tar.gz'])
        self.assertGreater(patch.stat().st_size, 2 << 20)
        out = self.fresh('limited.app')
        fd.apply_patch(self.base, patch, out)
        self.assertEqual(fd.same_tree(out, self.target), [])

    def test_a_rewrap_that_does_not_verify_is_dropped(self):
        """The generator's own check: when the patch with the engine re-wrap does not rebuild the target, it is made
        again without it (so the client never gets a re-wrap CI could not reproduce)."""
        real = fd.verify_patch

        def failing(old, new, patch, check=None):
            if any('gzip' in e for e in fd.show(patch)['entries']):
                return 'pretend zlib differs'
            return real(old, new, patch, check)
        fd.verify_patch = failing
        try:
            patch = Path(self.folder)/'verified.delta1'
            header = fd.verified_patch(self.base, self.target, patch)
        finally:
            fd.verify_patch = real
        self.assertFalse(any('gzip' in e for e in header['entries']))
        self.assertIsNone(fd.verify_patch(self.base, self.target, patch))

    def test_a_patch_that_does_not_verify_is_not_kept(self):
        real = fd.verify_patch
        fd.verify_patch = lambda *a, **k: 'pretend it differs'
        try:
            patch = Path(self.folder)/'unverified.delta1'
            with self.assertRaises(fd.DeltaError) as caught:
                fd.verified_patch(self.base, self.target, patch)
        finally:
            fd.verify_patch = real
        self.assertEqual(caught.exception.code, 'verify_failed')
        self.assertFalse(patch.exists())


def payload_patch(folder, header, ops, name='p.delta1'):
    """A patch file from a header (dict or bytes) and raw ops."""
    text = header if isinstance(header, bytes) else json.dumps(header, separators=(',', ':')).encode()
    raw, packed, out = Path(folder)/'raw', Path(folder)/'raw.xz', Path(folder)/name
    raw.write_bytes(struct.pack('<I', len(text)) + text + ops)
    fd.run_tool('xz', raw, packed)
    out.write_bytes(fd.MAGIC + packed.read_bytes())
    return out


def COPY(o, n):
    return struct.pack('<BQQ', 1, o, n)


def ADD(o, d):
    return struct.pack('<BQQ', 2, o, len(d)) + bytes(d)


def INSERT(d):
    return struct.pack('<BQ', 3, len(d)) + bytes(d)


END = b'\0'


def sha(data):
    return hashlib.sha256(data).hexdigest()


@needs_tool
class Rules(unittest.TestCase):
    """The rules both appliers enforce (spec 4.3, 4.4), on hand-made patches."""
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix='fork-delta-rules-'))
        self.base = build(self.folder/'Base.app', {'Contents/Info.plist': b'0123456789' * 10,
                                                   'Contents/_CodeSignature/CodeResources': b'seal'})

    def tearDown(self):
        shutil.rmtree(self.folder, ignore_errors=True)

    def header(self, info, ops, source='patch', extra=()):
        files = [{'path': 'Contents/Info.plist', 'type': 'file', 'size': len(info), 'sha256': sha(info), 'source': source},
                 {'path': 'Contents/_CodeSignature/CodeResources', 'type': 'file', 'size': 4, 'sha256': sha(b'seal'), 'source': 'keep'}]
        if source == 'patch':
            files[0]['base'] = {'path': 'Contents/Info.plist', 'size': 100, 'sha256': sha(b'0123456789' * 10)}
        listed = [{'path': 'Contents', 'type': 'dir'}, {'path': 'Contents/_CodeSignature', 'type': 'dir'}, *files, *extra]
        listed.sort(key=lambda e: e['path'].encode())
        return {'format': 1, 'identifier': 'x', 'from': 'a', 'to': 'b', 'opsSize': len(ops),
                'outputSize': sum(e['size'] for e in listed if e['type'] == 'file'), 'entries': listed}

    def apply(self, header, ops, raw=False):
        patch = payload_patch(self.folder, header if raw else header, ops)
        out = self.folder/'Out.app'
        shutil.rmtree(out, ignore_errors=True)
        try:
            fd.apply_patch(self.base, patch, out)
        except fd.DeltaError as error:
            self.assertFalse(out.exists())
            return error.code
        return out

    def test_ops(self):
        base = b'0123456789' * 10
        want = base[10:30] + bytes((b + 255) & 255 for b in base[0:5]) + b'new' + base[90:100]
        ops = COPY(10, 20) + ADD(0, [255] * 5) + INSERT(b'new') + COPY(90, 10) + END
        out = self.apply(self.header(want, ops), ops)
        self.assertIsInstance(out, Path)
        self.assertEqual((out/'Contents/Info.plist').read_bytes(), want)

    def test_rejected_ops(self):
        base = b'0123456789' * 10
        cases = {
            'copy past the base': (base[95:] + b'xxxxx', COPY(95, 10) + END, 'delta_bad_ops'),
            'add past the base': (base[:5], ADD(98, [0] * 5) + END, 'delta_bad_ops'),
            'longer than size': (base[:5], COPY(0, 6) + END, 'delta_bad_ops'),
            'shorter at END': (base[:5], COPY(0, 4) + END, 'delta_output_mismatch'),
            'wrong bytes': (base[:5], COPY(1, 5) + END, 'delta_output_mismatch'),
            'zero length': (base[:5], COPY(0, 0) + COPY(0, 5) + END, 'delta_bad_ops'),
            'unknown op': (base[:5], b'\x09' + END, 'delta_bad_ops'),
            'stream ends early': (base[:5], COPY(0, 5), 'delta_bad_ops'),
        }
        for name, (want, ops, code) in cases.items():
            with self.subTest(name):
                self.assertEqual(self.apply(self.header(want, ops), ops), code)
        want = base[:5]
        ops = COPY(0, 5) + END
        self.assertEqual(self.apply(self.header(want, ops), ops + b'\0'), 'delta_bad_ops')     # after the last END
        header = self.header(want, ops)
        header['opsSize'] += 1
        self.assertEqual(self.apply(header, ops), 'delta_bad_ops')                            # opsSize wrong
        ops = COPY(0, 5) + END
        self.assertEqual(self.apply(self.header(want, ops, source='new'), ops), 'delta_bad_ops')  # COPY in a new entry

    def test_rejected_headers(self):
        good = self.header(b'abc', INSERT(b'abc') + END, source='new')

        def changed(change):
            h = json.loads(json.dumps(good))
            change(h)
            return h
        def extra(*added):
            def change(h):
                h['entries'] = sorted(h['entries'] + list(added), key=lambda e: e['path'].encode())
                h['outputSize'] = sum(e['size'] for e in h['entries'] if e['type'] == 'file')
            return change
        f = {'type': 'file', 'size': 0, 'sha256': sha(b''), 'source': 'new'}
        cases = {
            'format 2': changed(lambda h: h.update(format=2)),
            'out of order': changed(lambda h: h['entries'].reverse()),
            'duplicate': changed(extra({**f, 'path': 'Contents/Info.plist'})),
            'case only': changed(extra({**f, 'path': 'Contents/info.plist'})),
            'dot dot': changed(extra({**f, 'path': 'Contents/../x'})),
            'absolute': changed(extra({**f, 'path': '/Contents/x'})),
            'not under Contents': changed(extra({**f, 'path': 'Other/x'})),
            'parent missing': changed(extra({**f, 'path': 'Contents/MacOS/x'})),
            'link out': changed(extra({'path': 'Contents/x', 'type': 'link', 'target': '../../etc'})),
            'non-ASCII': changed(extra({**f, 'path': 'Contents/é'})),
            'too many': changed(lambda h: h['entries'].extend({**f, 'path': f'Contents/z{i:05}'} for i in range(fd.ENTRY_LIMIT))),
            'no Info.plist': changed(lambda h: h['entries'].pop(1)),
            'base on new': changed(lambda h: h['entries'][1].update(base={'path': 'Contents/Info.plist'})),
            'gzip on new': changed(lambda h: h['entries'][1].update(gzip={})),
            'outputSize': changed(lambda h: h.update(outputSize=1)),
        }
        for name, header in cases.items():
            with self.subTest(name):
                with self.assertRaises(fd.DeltaError) as caught:
                    fd.validate_header(header)
                self.assertIn(caught.exception.code, ('delta_bad_header', 'delta_unsupported_format'))
        fd.validate_header(good)
        ops = INSERT(b'abc') + END
        self.assertEqual(self.apply(b'{' * 10, ops), 'delta_bad_header')
        self.assertEqual(self.apply(changed(lambda h: h.update(format=2)), ops), 'delta_unsupported_format')
        big = json.dumps(good).encode() + b' ' * fd.HEADER_LIMIT
        self.assertEqual(self.apply(big, ops), 'delta_bad_header')


@needs_tool
class Golden(unittest.TestCase):
    """The golden vector in tests/BunniDeltaTests.swift, through the Python applier: both implementations read the
    same fixed bytes, so neither can drift from the format."""
    def test_golden_vector(self):
        swift = SWIFT_TESTS.read_text()
        block = re.search(r'static let goldenPayload=\[(.*?)\]\.joined\(\)', swift, re.S).group(1)
        payload = bytes.fromhex(''.join(re.findall(r'"([0-9a-f]+)"', block)))
        hashes = dict(re.findall(r'"(Contents/[^"]+)":"([0-9a-f]{64})"', re.search(r'static let goldenHashes=\[(.*?)\]', swift, re.S).group(1)))
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            app = bytes((i * 7) & 255 for i in range(3000))
            base = build(folder/'Base.app', {'Contents/Info.plist': golden_plist('1.0-bunni'), 'Contents/MacOS/app': app,
                                             'Contents/_CodeSignature/CodeResources': b'seal-1' * 50,
                                             'Contents/Resources/same.txt': b'unchanged\n' * 10},
                         executables={'Contents/MacOS/app'})
            (folder/'raw').write_bytes(payload)
            fd.run_tool('xz', folder/'raw', folder/'raw.xz')
            patch = folder/'golden.delta1'
            patch.write_bytes(fd.MAGIC + (folder/'raw.xz').read_bytes())
            fd.apply_patch(base, patch, folder/'Out.app')
            got = {e['path']: e['sha256'] for e in fd.tree(folder/'Out.app') if e['type'] == 'file'}
            self.assertEqual(got, hashes)
            self.assertEqual(os.readlink(folder/'Out.app/Contents/Resources/link'), 'same.txt')
            self.assertTrue(os.access(folder/'Out.app/Contents/MacOS/app', os.X_OK))


def golden_plist(version):
    return ('<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>CFBundleIdentifier</key>'
            '<string>org.example.golden</string><key>CFBundleShortVersionString</key><string>' + version +
            '</string></dict></plist>\n').encode()


class Versions(unittest.TestCase):
    def test_number_and_newer_agree_with_the_swift_updater(self):
        swift = (ROOT/'tests/UpdateServiceTests.swift').read_text()
        table = re.findall(r'\("v([^"]+)","([^"]+)",(true|false)\)', swift)
        self.assertGreater(len(table), 5)
        for version, current, offered in table:
            with self.subTest(version=version, current=current):
                self.assertEqual(fd.newer(fd.number(version), fd.number(current)), offered == 'true')
        for value, number in [('1.6.3-discord', '1.6.3.0'), ('1.6.3-discord.2', '1.6.3.2'), ('1.6.3-bnuy.4', '1.6.3.4'),
                              ('1.6.4-bnuy', '1.6.4.0'), ('1.6.7-bunni.2', '1.6.7.2'), ('1.6.3', '1.6.3')]:
            self.assertEqual(fd.number(value), number)
        self.assertTrue(fd.newer('1.1', '1.0.9') and fd.newer('2.0.0', '1.10.3'))
        self.assertFalse(fd.newer('1.0', '1.0.0') or fd.newer('1.0.1-beta', '1.0.0') or fd.newer('1..2', '1.0'))


class Trees(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix='fork-delta-tree-'))

    def tearDown(self):
        shutil.rmtree(self.folder, ignore_errors=True)

    def refused(self, app):
        with self.assertRaises(fd.DeltaError):
            fd.tree(app)

    def app(self, name, files=None):
        return build(self.folder/name, files or {'Contents/Info.plist': b'x'})

    def test_odd_modes(self):
        for mode in (0o600, 0o775, 0o744, 0o4755):
            with self.subTest(oct(mode)):
                app = self.app(f'Mode{mode:o}.app')
                os.chmod(app/'Contents/Info.plist', mode)
                self.refused(app)

    def test_case_clash(self):
        app = self.app('Case.app', {'Contents/Info.plist': b'x', 'Contents/a': b'1'})
        try:
            (app/'Contents/A').write_bytes(b'2')
        except OSError:
            self.skipTest('this volume ignores case')
        if len(os.listdir(app/'Contents')) < 3:
            self.skipTest('this volume ignores case')
        self.refused(app)

    def test_non_ascii(self):
        app = self.app('Name.app', {'Contents/Info.plist': b'x', 'Contents/é': b'1'})
        self.refused(app)

    def test_socket(self):
        app = self.app('S.app')
        with socket.socket(socket.AF_UNIX) as s:
            try:
                s.bind(str(app/'Contents/s'))
            except OSError:
                self.skipTest('no socket here')
            self.refused(app)

    def test_link_out_and_top_level(self):
        app = self.app('Link.app')
        os.symlink('../../etc', app/'Contents/out')
        self.refused(app)
        other = self.app('Top.app')
        (other/'Extra').write_bytes(b'')
        self.refused(other)

    def test_a_good_tree(self):
        app = self.app('Good.app', {'Contents/Info.plist': b'x', 'Contents/MacOS/run': b'#!'})
        os.chmod(app/'Contents/MacOS/run', 0o755)
        os.symlink('../Info.plist', app/'Contents/MacOS/link')
        listed = fd.tree(app)
        self.assertEqual([e['path'] for e in listed], ['Contents', 'Contents/Info.plist', 'Contents/MacOS',
                                                       'Contents/MacOS/link', 'Contents/MacOS/run'])
        self.assertTrue(listed[-1]['executable'])
        self.assertEqual(fd.same_tree(app, app), [])


class Zlib(unittest.TestCase):
    def test_deflate_does_not_depend_on_chunking(self):
        """The client feeds zlib in pieces of any size; the bytes must be the same as the tool's 1 MiB pieces."""
        rng = random.Random(3)
        data = b''.join(rng.choice([rng.randbytes(3000), b'abc' * 2000, bytes(5000)]) for _ in range(800))
        for level in range(1, 10):
            whole = zlib.compressobj(level, zlib.DEFLATED, -15, 8, 0)
            expected = whole.compress(data) + whole.flush()
            pieces, at, out = zlib.compressobj(level, zlib.DEFLATED, -15, 8, 0), 0, []
            while at < len(data):
                n = rng.choice([1, 7, 512, 65_536, 1 << 20, rng.randrange(1, 300_000)])
                out.append(pieces.compress(data[at:at + n]))
                at += n
            out.append(pieces.flush())
            self.assertEqual(b''.join(out), expected, f'level {level}')

    @needs_tool
    def test_tool_rewraps_a_python_archive(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            gz = folder/'a.tar.gz'
            gz.write_bytes(archive([('x', random.Random(1).randbytes(300_000)), ('y', b'text ' * 100_000)], 'a.tar'))
            header, trailer, size = fd.gunzip(gz, folder/'a.tar')
            self.assertEqual(fd.gzip_level(gz, folder/'a.tar', header, trailer, size, folder), 3)
            fd.run_tool('gzip', folder/'a.tar', folder/'b.tar.gz', header, trailer, 3, 8, 0)
            self.assertEqual((folder/'b.tar.gz').read_bytes(), gz.read_bytes())


@needs_tool
class Release(unittest.TestCase):
    """fork_delta.py release with GitHub and the disk image tools replaced (the real ones need macOS and the fork)."""
    def test_release(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            versions = ['1.6.7-bunni', '1.6.7-bunni.2', '1.6.7-bunni.3', '1.6.7-bunni.4', '1.6.7-bunni.5']
            flag = '<key>BunniDeltaFormat</key><integer>1</integer>'
            apps = {}
            for v in versions + ['1.6.8-bunni']:
                capable = v not in ('1.6.7-bunni', '1.6.7-bunni.4')
                apps[v] = build(folder/f'{v}/Recall (Bunni).app', {
                    'Contents/Info.plist': plist(v, 'org.example.bunni', flag if capable else ''),
                    'Contents/_CodeSignature/CodeResources': f'seal {v}'.encode(),
                    'Contents/MacOS/Recall': random.Random(5).randbytes(300_000) + v.encode()})
            image = folder/'out/Recall-1.6.8-bunni.dmg'
            image.parent.mkdir()
            with open(image, 'wb') as file:
                file.truncate(10 << 20)
            images = {str(image): apps['1.6.8-bunni'].parent}
            releases = []
            for i, v in enumerate(versions):
                body = f'image {v}'.encode()
                digest = 'sha256:' + sha(b'tampered' if v == '1.6.7-bunni.3' else body)
                releases.append({'tag_name': f'v{v}', 'draft': False, 'prerelease': False,
                                 'assets': [{'id': i, 'name': f'Recall-{v}.dmg', 'digest': digest}]})
            releases.append({'tag_name': 'v1.6.9-bunni', 'assets': [{'id': 99, 'name': 'Recall-1.6.9-bunni.dmg'}]})
            releases.append({'tag_name': 'v1.6.7-bunni.9', 'draft': True, 'assets': [{'id': 98, 'name': 'Recall-1.6.7-bunni.9.dmg'}]})
            downloads = []

            class Seams(fd.Release):
                @staticmethod
                def releases(repo):
                    return releases

                @staticmethod
                def download(repo, asset, file):
                    v = versions[asset]
                    downloads.append(v)
                    Path(file).write_bytes(f'image {v}'.encode())
                    images[str(file)] = apps[v].parent

                @staticmethod
                def attach(disk, work):
                    return images[str(disk)]

                detach = staticmethod(lambda point: None)
                requirement = staticmethod(lambda app, work: 'requirement')
                signed = staticmethod(lambda app, requirement: True)

            out = folder/'out/delta'
            made = fd.release(image, '1.6.8-bunni', 'o/r', out, bases=3, seams=Seams)
            # Newest first; .4 has no flag and .3's image fails its digest, so the walk goes on to .2 and the first.
            self.assertEqual(downloads, ['1.6.7-bunni.5', '1.6.7-bunni.4', '1.6.7-bunni.3', '1.6.7-bunni.2', '1.6.7-bunni'])
            self.assertEqual(sorted(p.name for p in out.glob('*.delta1')),
                             ['Recall-1.6.8-bunni.from-1.6.7-bunni.2.delta1', 'Recall-1.6.8-bunni.from-1.6.7-bunni.5.delta1'])
            self.assertEqual(len(made), 2)
            self.assertFalse((folder/'out/delta.tmp').exists())
            for patch in out.glob('*.delta1'):
                header = fd.show(patch)
                self.assertEqual(header['to'], '1.6.8-bunni')
                with tempfile.TemporaryDirectory() as built:
                    fd.apply_patch(apps[header['from']], patch, Path(built)/'X.app')
                    self.assertEqual(fd.same_tree(Path(built)/'X.app', apps['1.6.8-bunni']), [])
            # The size rule: nothing is published over the ratio, and the run is still orderly.
            downloads.clear()
            self.assertEqual(fd.release(image, '1.6.8-bunni', 'o/r', out, bases=1, max_ratio=0.00001, seams=Seams), [])
            self.assertEqual([p.name for p in out.iterdir()], ['patches.json'])
            # Bases given as local images (updates-v2 spec 9.1): no GitHub lookup, and patches.json says what happened.
            downloads.clear()
            local = []
            for v in ('1.6.7-bunni.5', '1.6.7-bunni.4'):
                disk = folder/f'Recall-{v}.dmg'
                disk.write_bytes(b'image')
                images[str(disk)] = apps[v].parent
                local.append(disk)
            Seams.facts = staticmethod(lambda app: {'engine_sha256': 'e' * 64, 'minimum_macos': '26.5',
                                                    'entitlements_sha256': 'p' * 64})
            made = fd.release(image, '1.6.8-bunni', None, out, seams=Seams, base_images=local)
            self.assertEqual(downloads, [])
            self.assertEqual([p.name for p in made], ['Recall-1.6.8-bunni.from-1.6.7-bunni.5.delta1'])
            record = json.loads((out/'patches.json').read_text())
            self.assertEqual([(p['from'], p['bytes']) for p in record['patches']],
                             [('1.6.7-bunni.5', (out/made[0].name).stat().st_size)])
            self.assertEqual({b['version']: b['engine_sha256'] for b in record['bases']},
                             {'1.6.7-bunni.5': 'e' * 64, '1.6.7-bunni.4': 'e' * 64})
            self.assertIn('not patch-capable', record['skipped'][0]['reason'])
            # A base that fails the signature requirement gets no patch.
            Seams.signed = staticmethod(lambda app, requirement: False)
            self.assertEqual(fd.release(image, '1.6.8-bunni', 'o/r', out, bases=3, seams=Seams), [])


class Hooks(unittest.TestCase):
    """The two lines in Recall's files that turn patches on (spec 5.3)."""
    @staticmethod
    def body(text, header):
        """The text from `header` to the end of its braces (as tests/test_discord_hooks.py reads them)."""
        start = text.find(header)
        if start < 0:
            return None
        i, depth = text.index('{', start), 0
        for j in range(i, len(text)):
            depth += {'{': 1, '}': -1}.get(text[j], 0)
            if depth == 0:
                return text[start:j + 1]
        return None

    def section(self, file, header):
        text = self.body((SOURCES/file).read_text(), header)
        self.assertIsNotNone(text, f'{file}: {header} is gone')
        return text.splitlines()

    def test_install_goes_through_bunni(self):
        lines = self.section('AppModel.swift', 'func installUpdate()')
        self.assertEqual(len([l for l in lines if 'try await BunniUpdate.install(item,over:' in l]), 1)
        self.assertEqual([l for l in lines if 'UpdateInstaller.install(' in l], [])

    def test_the_sheet_shows_the_size(self):
        lines = self.section('UtilitySheets.swift', 'struct UpdateSheet')
        self.assertEqual(len([l for l in lines if 'BunniUpdateSource(update:item)' in l]), 1)


if __name__ == '__main__':
    unittest.main()

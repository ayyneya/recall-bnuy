#!/usr/bin/env python3
"""Bunni's update patches (docs/bunni-delta-updates-spec.md): one file that turns one exact installed app into the next
release's app, so an update downloads a few MB instead of the whole disk image.

  fork_delta.py make    --old OLD.app --new NEW.app --output FILE [--no-gzip-wrap]
  fork_delta.py apply   --base OLD.app --patch FILE --output OUT.app
  fork_delta.py show    FILE
  fork_delta.py release --image NEW.dmg --version VER --repo OWNER/NAME --output DIR [--bases 3] [--max-ratio 0.30]
                        [--no-gzip-wrap]

Standard library only. It imports and runs nothing else from the repository: the byte kernels are scripts/fork_delta.c,
compiled on demand with the system compiler against the system zlib (and Compression on macOS, liblzma elsewhere).
Every patch is applied again by this file's own applier and compared with the target before it is kept.
"""
import argparse
import concurrent.futures
import hashlib
import json
import mmap
import os
from pathlib import Path
import plistlib
import re
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import threading
import time

MAGIC = b'BUNNIDELTA1\n'
FORMAT = 1
GENERATOR = 'fork_delta.py 1'
HEADER_LIMIT = 4 << 20
ENTRY_LIMIT = 20000
OPS_LIMIT = 2 << 30
OUTPUT_LIMIT = 4 << 30
RAW_LIMIT = 4 << 30
# Largest input to one bsdiff run, per side (the tests lower it).
DIFF_LIMIT = 64 << 20
DIFF_SECONDS = 120
GZIP_MIN = 1 << 20
PROBE = 4 << 20
PROBE_MIN = 64 << 10
LEVELS = (3, 6, 9, 1, 2, 4, 5, 7, 8)
MAX_CANDIDATES = 6
VERSION = re.compile(r'^[A-Za-z0-9.-]+$')
HEX64 = re.compile(r'^[0-9a-f]{64}$')
SOURCE = Path(__file__).resolve().with_name('fork_delta.c')
COPY, ADD, INSERT, END = 1, 2, 3, 0
CHUNK = 1 << 20


class DeltaError(Exception):
    """A patch that can't be made or applied. `code` is one of the client's codes (spec 5.6) where one fits."""
    def __init__(self, code, at=''):
        super().__init__(f'{code} {at}'.strip())
        self.code, self.at = code, at


def log(*parts):
    print(*parts, flush=True)


# ---- versions (UpdateCheck.number and UpdateCheck.isNewer) ----

def number(version):
    match = re.search(r'-(discord|bnuy|bunni)', version)
    if not match:
        return version
    fix = version[match.end():][1:]
    return version[:match.start()] + '.' + (fix or '0')


def parts(value):
    fields = value.split('.')
    if not 1 <= len(fields) <= 4 or not all(re.fullmatch(r'[0-9]+', f) for f in fields):
        return None
    return [int(f) for f in fields]


def newer(candidate, current):
    a, b = parts(candidate), parts(current)
    if a is None or b is None:
        return False
    for i in range(max(len(a), len(b))):
        x, y = a[i] if i < len(a) else 0, b[i] if i < len(b) else 0
        if x != y:
            return x > y
    return False


# ---- the tool ----

_tool_lock = threading.Lock()
_tool = None


def tool():
    """Builds scripts/fork_delta.c once per run, into a temporary folder."""
    global _tool
    with _tool_lock:
        if _tool is None:
            folder = tempfile.mkdtemp(prefix='fork-delta-tool-')
            path = Path(folder)/'fork-delta-tool'
            if sys.platform == 'darwin':
                command = ['clang', '-O2', '-o', str(path), str(SOURCE), '-lz', '-lcompression']
            else:
                command = [os.environ.get('CC', 'cc'), '-O2', '-o', str(path), str(SOURCE), '-lz', '-llzma']
            subprocess.run(command, check=True)
            _tool = path
        return _tool


def run_tool(*args, timeout=None):
    result = subprocess.run([str(tool()), *map(str, args)], capture_output=True, text=True, timeout=timeout)
    if result.returncode != 0:
        raise DeltaError('tool_failed', (result.stderr.strip() or f'exit {result.returncode}')[:200])
    return result.stdout


# ---- files ----

def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as file:
        for chunk in iter(lambda: file.read(4 << 20), b''):
            digest.update(chunk)
    return digest.hexdigest()


def same_bytes(a, a_start, b, b_start, length):
    for done in range(0, length, 4 << 20):
        n = min(4 << 20, length - done)
        if a[a_start + done:a_start + done + n] != b[b_start + done:b_start + done + n]:
            return False
    return True


class Mapped:
    """A file's bytes, read-only; an empty file is an empty buffer."""
    def __init__(self, path):
        self.file = open(path, 'rb')
        self.size = os.fstat(self.file.fileno()).st_size
        self.bytes = mmap.mmap(self.file.fileno(), 0, access=mmap.ACCESS_READ) if self.size else b''

    def close(self):
        if self.size:
            self.bytes.close()
        self.file.close()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


# ---- paths and trees (spec 4.3) ----

def valid_path(path):
    if not isinstance(path, str) or not 1 <= len(path.encode('utf-8')) <= 1024:
        return False
    if any(not 0x20 <= ord(c) <= 0x7e for c in path) or '\\' in path or path.startswith('/'):
        return False
    components = path.split('/')
    return components[0] == 'Contents' and all(c not in ('', '.', '..') for c in components)


def valid_link(path, target):
    """Relative, not empty, no NUL, and never above the .app folder from the link's own folder."""
    if not isinstance(target, str) or not target or '\0' in target or target.startswith('/'):
        return False
    depth = len(path.split('/')) - 1
    for component in target.split('/'):
        if component == '..':
            depth -= 1
            if depth < 0:
                return False
        elif component not in ('', '.'):
            depth += 1
    return True


def tree(app):
    """Every directory, file and symlink under app/Contents, as header entries without `source`, in path order."""
    app = Path(app)
    top = sorted(os.listdir(app))
    if top != ['Contents']:
        raise DeltaError('odd_tree', f'top level is {top}')
    entries = []

    def walk(relative):
        info = os.lstat(app/relative)
        kind = stat.S_IFMT(info.st_mode)
        if not valid_path(relative):
            raise DeltaError('odd_tree', f'path {relative!r}')
        if kind == stat.S_IFDIR:
            entries.append({'path': relative, 'type': 'dir'})
            for name in os.listdir(app/relative):
                walk(f'{relative}/{name}')
        elif kind == stat.S_IFLNK:
            target = os.readlink(app/relative)
            if not valid_link(relative, target):
                raise DeltaError('odd_tree', f'link {relative} -> {target}')
            entries.append({'path': relative, 'type': 'link', 'target': target})
        elif kind == stat.S_IFREG:
            # Exactly 0644 or 0755: the client writes no other mode (and no setuid, setgid or sticky bit).
            mode = info.st_mode & 0o7777
            executable = bool(mode & 0o111)
            if mode != (0o755 if executable else 0o644):
                raise DeltaError('odd_tree', f'mode {oct(mode)} of {relative}')
            entry = {'path': relative, 'type': 'file', 'size': info.st_size, 'sha256': sha256(app/relative)}
            if executable:
                entry['executable'] = True
            entries.append(entry)
        else:
            raise DeltaError('odd_tree', f'{relative} is not a file, folder or link')

    walk('Contents')
    entries.sort(key=lambda e: e['path'].encode())
    folded = set()
    for e in entries:
        key = e['path'].lower()
        if key in folded:
            raise DeltaError('odd_tree', f'case clash at {e["path"]}')
        folded.add(key)
    return entries


def same_tree(a, b):
    """The differences between two app folders: paths, kinds, link text, bytes and executable bits."""
    def index(app):
        return {e['path']: e for e in tree(app)}
    left, right = index(a), index(b)
    out = []
    for path in sorted(set(left) | set(right), key=str.encode):
        x, y = left.get(path), right.get(path)
        if x is None or y is None:
            out.append(f'{path}: only in {"second" if x is None else "first"}')
        elif x != y:
            out.append(f'{path}: {x} != {y}')
    return out


def info_plist(app):
    with open(Path(app)/'Contents/Info.plist', 'rb') as file:
        return plistlib.load(file)


# ---- the header (spec 4.3, 4.6) ----

def is_int(value, low, high):
    return isinstance(value, int) and not isinstance(value, bool) and low <= value <= high


def is_hex(value, low, high):
    return isinstance(value, str) and low <= len(value) <= high and len(value) % 2 == 0 and re.fullmatch(r'[0-9a-f]*', value)


def validate_header(header):
    """Every rule the client enforces; raises delta_bad_header (or delta_unsupported_format)."""
    def bad(at=''):
        raise DeltaError('delta_bad_header', at)
    if not isinstance(header, dict):
        bad()
    if header.get('format') != FORMAT or isinstance(header.get('format'), bool):
        raise DeltaError('delta_unsupported_format', str(header.get('format')))
    for key in ('identifier', 'from', 'to'):
        if not isinstance(header.get(key), str) or not header[key]:
            bad(key)
    if not is_int(header.get('opsSize'), 0, OPS_LIMIT) or not is_int(header.get('outputSize'), 0, OUTPUT_LIMIT):
        bad('sizes')
    entries = header.get('entries')
    if not isinstance(entries, list) or not 1 <= len(entries) <= ENTRY_LIMIT:
        bad('entries')
    folders, folded, previous, total = set(), set(), None, 0
    files = set()
    for n, e in enumerate(entries):
        if not isinstance(e, dict):
            bad(str(n))
        path = e.get('path')
        if not valid_path(path):
            bad(str(n))
        key = path.encode()
        if previous is not None and key <= previous:
            bad(path)
        previous = key
        if path.lower() in folded:
            bad(path)
        folded.add(path.lower())
        if n == 0:
            if path != 'Contents' or e.get('type') != 'dir':
                bad(path)
        elif path.rsplit('/', 1)[0] not in folders:
            bad(path)
        kind = e.get('type')
        if kind == 'dir':
            folders.add(path)
        elif kind == 'link':
            if not valid_link(path, e.get('target')):
                bad(path)
        elif kind == 'file':
            if not is_int(e.get('size'), 0, OUTPUT_LIMIT) or not isinstance(e.get('sha256'), str) or not HEX64.match(e['sha256']):
                bad(path)
            if 'executable' in e and not isinstance(e['executable'], bool):
                bad(path)
            source, base, wrap = e.get('source'), e.get('base'), e.get('gzip')
            if source not in ('keep', 'patch', 'new'):
                bad(path)
            if base is not None:
                if source == 'new' or not isinstance(base, dict) or not valid_path(base.get('path')):
                    bad(path)
                if 'size' in base and not is_int(base['size'], 0, OUTPUT_LIMIT):
                    bad(path)
                if 'sha256' in base and (not isinstance(base['sha256'], str) or not HEX64.match(base['sha256'])):
                    bad(path)
            if source == 'patch' and (base is None or 'size' not in base or 'sha256' not in base):
                bad(path)
            if wrap is not None:
                if source != 'patch' or not isinstance(wrap, dict):
                    bad(path)
                if (not is_hex(wrap.get('header'), 20, 2 * HEADER_LIMIT) or not is_hex(wrap.get('trailer'), 16, 16)
                        or not wrap['header'].startswith('1f8b08')
                        or not is_int(wrap.get('level'), 1, 9) or not is_int(wrap.get('memLevel'), 1, 9)
                        or not is_int(wrap.get('strategy'), 0, 4) or not is_int(wrap.get('rawSize'), 0, RAW_LIMIT)
                        or not is_int(wrap.get('baseRawSize'), 0, RAW_LIMIT)):
                    bad(path)
            total += e['size']
            files.add(path)
        else:
            bad(path)
    if total != header['outputSize'] or total > OUTPUT_LIMIT:
        bad('outputSize')
    if 'Contents/Info.plist' not in files or 'Contents/_CodeSignature/CodeResources' not in files:
        bad('required files')
    return header


def read_patch(patch, scratch):
    """The header and the path of the decompressed payload (u32 length, header, ops) in scratch."""
    with open(patch, 'rb') as file:
        if file.read(len(MAGIC)) != MAGIC:
            raise DeltaError('delta_bad_header', 'magic')
        body = Path(scratch)/'patch.xz'
        with open(body, 'wb') as out:
            shutil.copyfileobj(file, out)
    payload = Path(scratch)/'payload'
    try:
        run_tool('unxz', body, payload)
    except DeltaError as error:
        raise DeltaError('delta_decode_failed', error.at) from None
    finally:
        body.unlink()
    with open(payload, 'rb') as file:
        head = file.read(4)
        if len(head) < 4:
            raise DeltaError('delta_bad_header', 'length')
        length, = struct.unpack('<I', head)
        if not 1 <= length <= HEADER_LIMIT:
            raise DeltaError('delta_bad_header', 'length')
        text = file.read(length)
    if len(text) != length:
        raise DeltaError('delta_bad_header', 'length')
    try:
        header = json.loads(text.decode('utf-8'))
    except (UnicodeDecodeError, ValueError):
        raise DeltaError('delta_bad_header', 'json') from None
    validate_header(header)
    if os.path.getsize(payload) != 4 + length + header['opsSize']:
        raise DeltaError('delta_bad_ops', 'opsSize')
    return header, payload, 4 + length


def show(patch):
    with tempfile.TemporaryDirectory() as scratch:
        header, _, _ = read_patch(patch, scratch)
    return header


# ---- making a patch (spec 7.2) ----

class Ops:
    """The ops stream being written, with adjacent COPYs of adjacent base ranges merged."""
    def __init__(self, path):
        self.file = open(path, 'wb')
        self.pending = None

    def flush(self):
        if self.pending:
            self.file.write(struct.pack('<BQQ', COPY, *self.pending))
            self.pending = None

    def copy(self, offset, length):
        if length <= 0:
            return
        if self.pending and self.pending[0] + self.pending[1] == offset:
            self.pending = (self.pending[0], self.pending[1] + length)
        else:
            self.flush()
            self.pending = (offset, length)

    def insert(self, source, start, length):
        """INSERT of source[start, +length), source a path or a buffer."""
        if length <= 0:
            return
        self.flush()
        self.file.write(struct.pack('<BQ', INSERT, length))
        if isinstance(source, (str, Path)):
            with open(source, 'rb') as file:
                file.seek(start)
                left = length
                while left:
                    chunk = file.read(min(CHUNK, left))
                    if not chunk:
                        raise DeltaError('short_read', str(source))
                    self.file.write(chunk)
                    left -= len(chunk)
        else:
            for done in range(0, length, CHUNK):
                self.file.write(source[start + done:start + min(length, done + CHUNK)])

    def raw(self, path):
        """Ops the tool wrote."""
        self.flush()
        with open(path, 'rb') as file:
            shutil.copyfileobj(file, self.file)

    def end(self):
        self.flush()
        self.file.write(bytes([END]))

    def close(self):
        self.flush()
        self.file.close()


def diff_file(old, old_start, old_length, new, new_start, new_length, out):
    """The tool's ops for one range pair; False when it took longer than DIFF_SECONDS."""
    try:
        run_tool('diff', old, old_start, old_length, new, new_start, new_length, out, timeout=DIFF_SECONDS)
    except subprocess.TimeoutExpired:
        return False
    return True


def tar_spans(path):
    """[(name, start, end)] of a tar's members, and its tail start; None when it isn't one or is irregular."""
    try:
        with tarfile.open(path, 'r:') as archive:
            members = archive.getmembers()
    except (tarfile.TarError, OSError, EOFError, ValueError):
        return None
    if not members:
        return None
    size = os.path.getsize(path)
    spans = []
    for i, m in enumerate(members):
        end = members[i + 1].offset if i + 1 < len(members) else (m.offset_data + m.size + 511) // 512 * 512
        spans.append((m.name, m.offset, end))
    if spans[0][1] != 0 or any(s[1] >= s[2] for s in spans) or any(a[2] != b[1] for a, b in zip(spans, spans[1:])):
        return None
    if spans[-1][2] > size:
        return None
    return spans, spans[-1][2]


def raw_ops(old_raw, new_raw, out, work):
    """Ops (without END) turning one tar into another, member by member (spec 7.2)."""
    ops = Ops(out)
    piece = Path(work)/'piece.ops'
    old_size, new_size = os.path.getsize(old_raw), os.path.getsize(new_raw)
    try:
        old_spans, new_spans = tar_spans(old_raw), tar_spans(new_raw)
        if old_spans is None or new_spans is None:
            if old_size <= DIFF_LIMIT and new_size <= DIFF_LIMIT and diff_file(old_raw, 0, old_size, new_raw, 0, new_size, piece):
                ops.raw(piece)
            else:
                ops.insert(new_raw, 0, new_size)
            return
        base = {}
        for name, start, end in old_spans[0]:
            base.setdefault(name, (start, end))
        with Mapped(old_raw) as old, Mapped(new_raw) as new:
            pairs = [(base.get(name), (start, end)) for name, start, end in new_spans[0]]
            pairs.append(((old_spans[1], old_size), (new_spans[1], new_size)))
            for theirs, (start, end) in pairs:
                length = end - start
                if length <= 0:
                    continue
                if theirs and theirs[1] - theirs[0] == length and same_bytes(old.bytes, theirs[0], new.bytes, start, length):
                    ops.copy(theirs[0], length)
                elif (theirs and theirs[1] > theirs[0] and theirs[1] - theirs[0] <= DIFF_LIMIT and length <= DIFF_LIMIT
                        and diff_file(old_raw, theirs[0], theirs[1] - theirs[0], new_raw, start, length, piece)):
                    ops.raw(piece)
                else:
                    ops.insert(new_raw, start, length)
    finally:
        ops.close()
        piece.unlink(missing_ok=True)


def gunzip(path, out):
    """(header hex, trailer hex, raw size) of a one-member gzip file, its content written to out."""
    header, trailer, size = run_tool('gunzip', path, out).split()
    return header, trailer, int(size)


def gzip_level(target, raw, header, trailer, size, work):
    """The level at which zlib (raw deflate, memLevel 8, default strategy) gives exactly `target`; None if none."""
    probe = Path(work)/'probe.gz'
    whole = size < PROBE
    expected = sha256(target)
    try:
        with open(target, 'rb') as file:
            head = file.read(2 * PROBE + len(header))
        for level in LEVELS:
            if whole:
                run_tool('gzip', raw, probe, header, trailer, level, 8, 0)
                if sha256(probe) == expected:
                    return level
                continue
            run_tool('gzip', raw, probe, header, trailer, level, 8, 0, PROBE)
            emitted = probe.read_bytes()
            if len(emitted) - len(header) // 2 >= PROBE_MIN and head.startswith(emitted):
                run_tool('gzip', raw, probe, header, trailer, level, 8, 0)
                return level if sha256(probe) == expected else None
        return None
    finally:
        probe.unlink(missing_ok=True)


class Shared:
    """Work shared by content hash between patches of one run: raw ops for an engine pair are made once."""
    def __init__(self, folder):
        self.folder = Path(folder)
        self.lock = threading.Lock()
        self.jobs = {}

    def once(self, key, make):
        with self.lock:
            job = self.jobs.get(key)
            if job is None:
                job = self.jobs[key] = {'event': threading.Event(), 'value': None, 'error': None, 'owner': True}
                owner = True
            else:
                owner = False
        if owner:
            try:
                job['value'] = make()
            except BaseException as error:  # noqa: BLE001 - handed to every waiter
                job['error'] = error
            job['event'].set()
        job['event'].wait()
        if job['error']:
            raise job['error']
        return job['value']


def gzip_entry(old_path, new_path, base_sha, target_sha, work, shared):
    """The gzip re-wrap of one changed archive: (gzip object, path of its raw ops without END), or None."""
    folder = Path(shared.folder)/f'gz-{base_sha[:16]}-{target_sha[:16]}'

    def make():
        folder.mkdir(parents=True, exist_ok=True)
        old_raw, new_raw = folder/'old.raw', folder/'new.raw'
        try:
            _, _, base_raw = gunzip(old_path, old_raw)
            header, trailer, raw_size = gunzip(new_path, new_raw)
        except DeltaError:
            return None
        level = gzip_level(new_path, new_raw, header, trailer, raw_size, folder)
        if level is None:
            log(f'  {Path(new_path).name}: no zlib level reproduces it')
            return None
        raw_ops(old_raw, new_raw, folder/'raw.ops', folder)
        old_raw.unlink()
        new_raw.unlink()
        return ({'header': header, 'trailer': trailer, 'level': level, 'memLevel': 8, 'strategy': 0,
                 'rawSize': raw_size, 'baseRawSize': base_raw}, folder/'raw.ops')
    return shared.once((base_sha, target_sha), make)


def make_patch(old, new, output, gzip_wrap=True, shared=None, limit=None):
    """Writes the patch from app `old` to app `new` to `output`; returns its header. `limit`: give up (too_large)
    as soon as the patch is certain to be bigger."""
    old, new = Path(old), Path(new)
    old_info, new_info = info_plist(old), info_plist(new)
    identifier = new_info.get('CFBundleIdentifier')
    if old_info.get('CFBundleIdentifier') != identifier or not identifier:
        raise DeltaError('identifier_differs')
    versions = old_info.get('CFBundleShortVersionString'), new_info.get('CFBundleShortVersionString')
    if not all(isinstance(v, str) and VERSION.match(v) for v in versions):
        raise DeltaError('odd_version', str(versions))
    old_entries, new_entries = tree(old), tree(new)
    base_files = [e for e in old_entries if e['type'] == 'file']
    by_path = {e['path']: e for e in base_files}
    by_hash = {}
    for e in base_files:
        by_hash.setdefault(e['sha256'], e)
    with tempfile.TemporaryDirectory(prefix='fork-delta-make-') as work:
        work = Path(work)
        shared = shared or Shared(work)
        ops_path, piece = work/'ops', work/'piece.ops'
        ops = Ops(ops_path)
        entries, incompressible = [], 0
        for e in new_entries:
            if e['type'] != 'file':
                entries.append(e)
                continue
            entry, path = dict(e), e['path']
            same, twin = by_path.get(path), by_hash.get(e['sha256'])
            if same and same['sha256'] == e['sha256']:
                entry['source'] = 'keep'
            elif twin:
                entry.update(source='keep', base={'path': twin['path'], 'size': twin['size'], 'sha256': twin['sha256']})
            elif same:
                entry.update(source='patch', base={'path': path, 'size': same['size'], 'sha256': same['sha256']})
                done = False
                if gzip_wrap and e['size'] >= GZIP_MIN and same['size'] >= 3:
                    with open(old/path, 'rb') as a, open(new/path, 'rb') as b:
                        wrapped = a.read(3) == b'\x1f\x8b\x08' and b.read(3) == b'\x1f\x8b\x08'
                    found = gzip_entry(old/path, new/path, same['sha256'], e['sha256'], work, shared) if wrapped else None
                    if found:
                        entry['gzip'], raw = found
                        ops.raw(raw)
                        ops.end()
                        done = True
                if not done and same['size'] <= DIFF_LIMIT and e['size'] <= DIFF_LIMIT and \
                        diff_file(old/path, 0, same['size'], new/path, 0, e['size'], piece):
                    ops.raw(piece)
                    ops.end()
                    done = True
                if not done:
                    entry['source'] = 'new'
                    del entry['base']
            else:
                entry['source'] = 'new'
            if entry['source'] == 'new':
                with open(new/path, 'rb') as file:
                    if file.read(2) == b'\x1f\x8b':
                        incompressible += e['size']
                if limit is not None and incompressible > limit:
                    ops.close()
                    raise DeltaError('too_large', path)
                ops.insert(new/path, 0, e['size'])
                ops.end()
            entries.append(entry)
        ops.close()
        piece.unlink(missing_ok=True)
        header = {'format': FORMAT, 'identifier': identifier, 'from': versions[0], 'to': versions[1],
                  'opsSize': ops_path.stat().st_size,
                  'outputSize': sum(e['size'] for e in entries if e['type'] == 'file'),
                  'generator': GENERATOR, 'entries': entries}
        validate_header(header)
        text = json.dumps(header, separators=(',', ':'), ensure_ascii=True).encode()
        if len(text) > HEADER_LIMIT:
            raise DeltaError('header_too_large')
        payload = work/'payload'
        with open(payload, 'wb') as out:
            out.write(struct.pack('<I', len(text)))
            out.write(text)
            with open(ops_path, 'rb') as file:
                shutil.copyfileobj(file, out)
        ops_path.unlink()
        packed = work/'payload.xz'
        run_tool('xz', payload, packed)
        with open(output, 'wb') as out:
            out.write(MAGIC)
            with open(packed, 'rb') as file:
                shutil.copyfileobj(file, out)
    return header


# ---- applying a patch: the verifier, a second implementation of the client's applier (spec 5.1) ----

def add_bytes(base, delta):
    """(base[i] + delta[i]) mod 256 for equal-length byte strings, eight bits at a time without carries between them."""
    n = len(delta)
    if not n:
        return b''
    a, d = int.from_bytes(base, 'little'), int.from_bytes(delta, 'little')
    low, high = int.from_bytes(b'\x7f' * n, 'little'), int.from_bytes(b'\x80' * n, 'little')
    return (((a & low) + (d & low)) ^ ((a ^ d) & high)).to_bytes(n, 'little')


class Reader:
    def __init__(self, buffer, start, end):
        self.buffer, self.at, self.end = buffer, start, end

    def take(self, n):
        if n < 0 or self.at + n > self.end:
            raise DeltaError('delta_bad_ops', 'short')
        out = self.buffer[self.at:self.at + n]
        self.at += n
        return out


def run_ops(reader, base, size, new_only, write, at):
    """Runs one entry's ops; `write` gets the output in pieces of at most 1 MiB."""
    produced = 0
    base_size = len(base)
    while True:
        op = reader.take(1)[0]
        if op == END:
            if produced != size:
                raise DeltaError('delta_output_mismatch', at)
            return
        if op in (COPY, ADD):
            if new_only:
                raise DeltaError('delta_bad_ops', at)
            offset, length = struct.unpack('<QQ', reader.take(16))
            if length < 1 or offset + length > base_size or produced + length > size:
                raise DeltaError('delta_bad_ops', at)
            for done in range(0, length, CHUNK):
                n = min(CHUNK, length - done)
                piece = base[offset + done:offset + done + n]
                write(piece if op == COPY else add_bytes(piece, reader.take(n)))
            produced += length
        elif op == INSERT:
            length, = struct.unpack('<Q', reader.take(8))
            if length < 1 or produced + length > size:
                raise DeltaError('delta_bad_ops', at)
            for done in range(0, length, CHUNK):
                write(reader.take(min(CHUNK, length - done)))
            produced += length
        else:
            raise DeltaError('delta_bad_ops', at)


def regular(path):
    try:
        info = os.lstat(path)
    except OSError:
        return None
    return info if stat.S_ISREG(info.st_mode) else None


def base_of(entry):
    return (entry.get('base') or {}).get('path', entry['path'])


def check_base(header, base):
    for e in header['entries']:
        if e['type'] != 'file' or e['source'] == 'new':
            continue
        path = Path(base)/base_of(e)
        info = regular(path)
        want = e['base'] if e['source'] == 'patch' else {'size': (e.get('base') or {}).get('size', e['size'])}
        if info is None or info.st_size != want['size']:
            raise DeltaError('delta_base_mismatch', base_of(e))
        if e['source'] == 'patch' and sha256(path) != want['sha256']:
            raise DeltaError('delta_base_mismatch', base_of(e))


def create(path):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    return os.fdopen(fd, 'wb')


def apply_patch(base, patch, out):
    """Builds `out` (which must not exist) from app `base` and `patch`, enforcing every rule the client enforces."""
    base, out = Path(base), Path(out)
    os.mkdir(out, 0o755)
    try:
        with tempfile.TemporaryDirectory(prefix='fork-delta-apply-') as scratch:
            header, payload, start = read_patch(patch, scratch)
            check_base(header, base)
            with Mapped(payload) as data:
                reader = Reader(data.bytes, start, data.size)
                for e in header['entries']:
                    target = out/e['path']
                    if e['type'] == 'dir':
                        os.mkdir(target, 0o755)
                    elif e['type'] == 'link':
                        os.symlink(e['target'], target)
                    else:
                        build_file(e, base, target, reader, Path(scratch))
                if reader.at != reader.end:
                    raise DeltaError('delta_bad_ops', 'trailing')
    except BaseException:
        shutil.rmtree(out, ignore_errors=True)
        raise
    return header


def build_file(e, base, target, reader, scratch):
    path, digest = e['path'], hashlib.sha256()
    mode = 0o755 if e.get('executable') else 0o644
    if e['source'] == 'keep':
        source = base/base_of(e)
        fd = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
        with os.fdopen(fd, 'rb') as src, create(target) as dst:
            shutil.copyfileobj(src, dst, CHUNK)
        if os.path.getsize(target) != e['size'] or sha256(target) != e['sha256']:
            raise DeltaError('delta_base_mismatch', path)
        os.chmod(target, mode)
        return
    wrap = e.get('gzip')
    with Mapped(base/e['base']['path']) if e['source'] == 'patch' else _Empty() as source:
        if wrap:
            base_raw = scratch/'base.raw'
            try:
                gunzip(base/e['base']['path'], base_raw)
            except DeltaError:
                raise DeltaError('delta_base_mismatch', path) from None
            if os.path.getsize(base_raw) != wrap['baseRawSize']:
                raise DeltaError('delta_base_mismatch', path)
            new_raw = scratch/'new.raw'
            with Mapped(base_raw) as raw, open(new_raw, 'wb') as file:
                run_ops(reader, raw.bytes, wrap['rawSize'], False, file.write, path)
            base_raw.unlink()
            try:
                run_tool('gzip', new_raw, target, wrap['header'], wrap['trailer'], wrap['level'], wrap['memLevel'], wrap['strategy'])
            except DeltaError:
                raise DeltaError('delta_gzip_mismatch', path) from None
            new_raw.unlink()
            if os.path.getsize(target) != e['size'] or sha256(target) != e['sha256']:
                raise DeltaError('delta_gzip_mismatch', path)
        else:
            with create(target) as file:
                def write(piece):
                    digest.update(piece)
                    file.write(piece)
                run_ops(reader, source.bytes, e['size'], e['source'] == 'new', write, path)
            if digest.hexdigest() != e['sha256']:
                raise DeltaError('delta_output_mismatch', path)
    os.chmod(target, mode)


class _Empty:
    bytes = b''

    def __enter__(self):
        return self

    def __exit__(self, *_):
        pass


def verified_patch(old, new, output, gzip_wrap=True, shared=None, limit=None):
    """make_patch, then apply it to `old` with the verifier and require the result to equal `new` byte for byte.
    When a patch with a gzip re-wrap does not reproduce, it is made again without one (the archive then travels whole,
    which the size rule normally drops)."""
    header = make_patch(old, new, output, gzip_wrap=gzip_wrap, shared=shared, limit=limit)
    problem = verify_patch(old, new, output)
    if problem and any('gzip' in e for e in header['entries']):
        log(f'  the patch with a gzip re-wrap did not verify ({problem}); trying without')
        header = make_patch(old, new, output, gzip_wrap=False, shared=shared, limit=limit)
        problem = verify_patch(old, new, output)
    if problem:
        os.unlink(output)
        raise DeltaError('verify_failed', problem)
    return header


def verify_patch(old, new, patch, check=None):
    """None when applying `patch` to `old` gives exactly `new` (and passes `check`, given the result), else why not."""
    with tempfile.TemporaryDirectory(prefix='fork-delta-verify-') as folder:
        result = Path(folder)/'result.app'
        try:
            apply_patch(old, patch, result)
        except DeltaError as error:
            return str(error)
        differences = same_tree(result, new)
        if differences:
            return f'{len(differences)} differences, first {differences[0]}'
        return check(result) if check else None


# ---- release (spec 7.2, run by the publish job) ----

def gh_json(*args):
    return json.loads(subprocess.run(['gh', 'api', *args], check=True, capture_output=True, text=True).stdout)


def gh_download(repo, asset, file):
    with open(file, 'wb') as out:
        subprocess.run(['gh', 'api', f'repos/{repo}/releases/assets/{asset}', '-H', 'Accept: application/octet-stream'],
                       check=True, stdout=out)


def gh_checksum(repo, asset, file):
    gh_download(repo, asset['id'], file)
    return Path(file).read_text().split()[0].lower()


def attach(image, folder):
    output = subprocess.run(['hdiutil', 'attach', '-nobrowse', '-readonly', '-noautoopen', '-mountrandom', str(folder),
                             '-plist', str(image)], check=True, capture_output=True).stdout
    points = [e['mount-point'] for e in plistlib.loads(output).get('system-entities', []) if 'mount-point' in e]
    if not points:
        raise DeltaError('mount_failed', Path(image).name)
    return Path(points[0])


def detach(point):
    subprocess.run(['hdiutil', 'detach', str(point), '-force'], capture_output=True)


def the_app(folder):
    apps = [p for p in Path(folder).iterdir() if p.suffix == '.app' and not p.is_symlink()]
    if len(apps) != 1:
        raise DeltaError('no_app', str(folder))
    return apps[0]


def leaf_requirement(app, folder):
    prefix = Path(folder)/'certificate'
    subprocess.run(['codesign', '-d', f'--extract-certificates={prefix}', str(app)], check=True, capture_output=True)
    leaf = hashlib.sha1(Path(f'{prefix}0').read_bytes()).hexdigest()
    return f'=identifier "{info_plist(app)["CFBundleIdentifier"]}" and certificate leaf = H"{leaf}"'


def signed(app, requirement):
    return subprocess.run(['codesign', '--verify', '--deep', '--strict', f'-R{requirement}', str(app)],
                          capture_output=True).returncode == 0


def candidates(releases, version):
    """(version, dmg asset, checksum asset or None) of each earlier release, newest first."""
    out = []
    for release in releases:
        tag = release.get('tag_name') or ''
        if release.get('draft') or release.get('prerelease') or not tag.startswith('v'):
            continue
        x = tag[1:]
        if not VERSION.match(x) or not newer(number(version), number(x)):
            continue
        assets = release.get('assets') or []
        images = [a for a in assets if (a.get('name') or '').endswith(f'-{x}.dmg')]
        if len(images) != 1:
            continue
        checksum = next((a for a in assets if a.get('name') == images[0]['name'] + '.sha256'), None)
        out.append((x, images[0], checksum))
    out.sort(key=lambda c: [int(p) for p in (parts(number(c[0])) or [0])], reverse=True)
    return out


def base_facts(app):
    """What the kind contract compares (updates-v2 spec 10.4): the engine, the minimum macOS and the permissions."""
    facts = {'engine_sha256': None, 'minimum_macos': info_plist(app).get('LSMinimumSystemVersion'),
             'entitlements_sha256': None}
    try:
        facts['engine_sha256'] = json.loads((app/'Contents/Resources/release.json').read_text())['runtimeSHA256'].lower()
    except (OSError, ValueError, KeyError, AttributeError):
        pass
    try:
        found = subprocess.run(['codesign', '-d', '--entitlements', '-', '--xml', str(app)], capture_output=True)
    except OSError:
        return facts
    if found.returncode == 0:
        try:
            entitlements = plistlib.loads(found.stdout) if found.stdout.strip() else {}
            facts['entitlements_sha256'] = entitlements_digest(entitlements)
        except Exception:  # noqa: BLE001 - unreadable entitlements only make the contract say "use big"
            pass
    return facts


def patches_record(version, records):
    """patches.json: the patches made, the bases with none and why, and the facts of every base that was read."""
    out = {'version': version, 'patches': [], 'skipped': [], 'bases': []}
    for record in records.values():
        if record.get('name'):
            out['patches'].append({'from': record['from'], 'to': version, 'format': 1, 'file': record['name'],
                                   'bytes': record['bytes'], 'seconds': record.get('seconds', 0.0),
                                   'gzip': bool(record.get('gzip'))})
        else:
            out['skipped'].append({'from': record['from'], 'reason': record.get('reason') or 'no patch'})
        if 'minimum_macos' in record:
            out['bases'].append({'version': record['from'], 'engine_sha256': record.get('engine_sha256'),
                                 'minimum_macos': record.get('minimum_macos'),
                                 'entitlements_sha256': record.get('entitlements_sha256'),
                                 'image': record.get('image')})
    return out


def entitlements_digest(entitlements):
    """The same digest fork_release.py writes into facts.json, whatever the property list's layout."""
    return hashlib.sha256(json.dumps(entitlements, sort_keys=True).encode()).hexdigest()


class Release:
    """Seams for the tests: GitHub and the disk image tools."""
    releases = staticmethod(lambda repo: gh_json(f'repos/{repo}/releases?per_page=30'))
    download = staticmethod(gh_download)
    checksum = staticmethod(gh_checksum)
    attach = staticmethod(attach)
    detach = staticmethod(detach)
    requirement = staticmethod(leaf_requirement)
    signed = staticmethod(signed)
    facts = staticmethod(base_facts)


def release(image, version, repo, output, bases=3, max_ratio=0.30, gzip_wrap=True, seams=Release, base_images=None):
    """Patches to the new image. With `base_images` (updates-v2 spec 9.1) the bases are those local images, chosen
    and checked by fork_patches.py; without, the newest releases of `repo` (the old lookup, kept for one release).
    Writes patches.json beside the patches: each base, its facts, and its patch or the reason there is none."""
    image, output = Path(image), Path(output)
    if not VERSION.match(version) or not image.name.endswith(f'-{version}.dmg'):
        raise SystemExit(f'{image.name} is not the image of {version}')
    prefix = image.name[:-len(f'-{version}.dmg')]
    limit = int(max_ratio * image.stat().st_size)
    lines, mounts, made, records = [], [], [], {}
    started = time.time()
    tool()
    with tempfile.TemporaryDirectory(prefix='fork-delta-release-') as work:
        work = Path(work)
        try:
            target = the_app(seams.attach(image, work))
            mounts.append(target.parent)
            info = info_plist(target)
            if info.get('CFBundleShortVersionString') != version:
                raise SystemExit(f'{target.name} is {info.get("CFBundleShortVersionString")}, not {version}')
            requirement = seams.requirement(target, work)
            usable = []

            def capable(x, app):
                base_info = info_plist(app)
                flag = base_info.get('BunniDeltaFormat')
                if base_info.get('CFBundleIdentifier') != info.get('CFBundleIdentifier'):
                    return 'another app'
                if not isinstance(flag, int) or isinstance(flag, bool) or flag < 1:
                    return 'not patch-capable (no BunniDeltaFormat)'
                if base_info.get('CFBundleShortVersionString') != x:
                    return 'its app has another version'
                if not seams.signed(app, requirement):
                    return 'not signed with this release certificate'
                return None

            for disk in base_images or []:
                disk = Path(disk)
                x = disk.name[len(prefix) + 1:-len('.dmg')] if disk.name.startswith(prefix + '-') else disk.stem
                why = None
                try:
                    app = the_app(seams.attach(disk, work))
                    mounts.append(app.parent)
                    x = info_plist(app).get('CFBundleShortVersionString') or x
                    records[x] = {'from': x, 'to': version, 'format': 1, 'image': disk.name, **seams.facts(app)}
                    why = capable(x, app)
                    if why is None:
                        usable.append((x, app))
                except (DeltaError, subprocess.CalledProcessError, OSError) as error:
                    why = f'could not be read ({error})'
                if why:
                    records.setdefault(x, {'from': x, 'to': version, 'format': 1, 'image': disk.name})['reason'] = why
                    lines.append(f'{x}: no patch, {why}')
            for x, asset, checksum in ([] if base_images is not None else
                                       candidates(seams.releases(repo), version)[:MAX_CANDIDATES]):
                if len(usable) >= bases:
                    break
                why = None
                try:
                    disk = work/f'base-{x}.dmg'
                    seams.download(repo, asset['id'], disk)
                    digest = asset.get('digest') or ''
                    expected = digest[7:].lower() if digest.startswith('sha256:') else \
                        (seams.checksum(repo, checksum, work/f'base-{x}.sha256') if checksum else '')
                    if not HEX64.match(expected or '') or sha256(disk) != expected:
                        why = 'its disk image does not match its published SHA-256'
                    else:
                        app = the_app(seams.attach(disk, work))
                        mounts.append(app.parent)
                        why = capable(x, app)
                        if why is None:
                            usable.append((x, app))
                except (DeltaError, subprocess.CalledProcessError, OSError) as error:
                    why = f'could not be read ({error})'
                if why:
                    lines.append(f'{x}: no patch, {why}')
            if not usable:
                lines.append('no patch-capable base')
            shared = Shared(work)

            def one(x, app):
                began = time.time()
                record = records.setdefault(x, {'from': x, 'to': version, 'format': 1})
                text = attempt(x, app, began)
                record['seconds'] = round(time.time() - began, 1)
                patch = work/f'{prefix}-{version}.from-{x}.delta1'
                if patch in made:
                    record.update(name=patch.name, bytes=patch.stat().st_size,
                                  gzip=sum(1 for e in show(patch)['entries'] if 'gzip' in e))
                else:
                    record['reason'] = text.split(', ', 1)[-1] if ', ' in text else text
                return text

            def attempt(x, app, began):
                patch = work/f'{prefix}-{version}.from-{x}.delta1'
                try:
                    make_patch(app, target, patch, gzip_wrap=gzip_wrap, shared=shared, limit=limit)
                    if patch.stat().st_size > limit:
                        return f'{x}: no patch, {patch.stat().st_size} bytes is over {max_ratio:.0%} of the image'
                    check = lambda result: None if seams.signed(result, requirement) else 'the result fails codesign'
                    problem = verify_patch(app, target, patch, check)
                    if problem and gzip_wrap and any('gzip' in e for e in show(patch)['entries']):
                        log(f'{x}: the gzip re-wrap did not verify ({problem}); trying without')
                        make_patch(app, target, patch, gzip_wrap=False, shared=shared, limit=limit)
                        if patch.stat().st_size > limit:
                            return f'{x}: no patch, over {max_ratio:.0%} of the image without the gzip re-wrap'
                        problem = verify_patch(app, target, patch, check)
                    if problem:
                        return f'{x}: no patch, it did not verify ({problem})'
                    made.append(patch)
                    return f'{x}: {patch.name}, {patch.stat().st_size} bytes, {time.time() - began:.1f} s'
                except DeltaError as error:
                    return f'{x}: no patch ({error})'
                except Exception as error:  # noqa: BLE001 - one base never stops the others
                    return f'{x}: no patch (unexpected: {error!r})'

            with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
                lines += list(pool.map(lambda pair: one(*pair), usable))
        finally:
            for point in reversed(mounts):
                seams.detach(point)
        staging = output.with_name(output.name + '.tmp')
        shutil.rmtree(staging, ignore_errors=True)
        staging.mkdir(parents=True)
        for patch in made:
            shutil.move(str(patch), staging/patch.name)
        (staging/'patches.json').write_text(json.dumps(patches_record(version, records), indent=1) + '\n')
        shutil.rmtree(output, ignore_errors=True)
        staging.rename(output)
    lines.append(f'{len(made)} patch(es) in {time.time() - started:.0f} s')
    for line in lines:
        log(line)
    summary = os.environ.get('GITHUB_STEP_SUMMARY')
    if summary:
        with open(summary, 'a') as file:
            file.write('### Update patches\n\n' + ''.join(f'- {line}\n' for line in lines))
    return made


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    make = commands.add_parser('make')
    make.add_argument('--old', type=Path, required=True)
    make.add_argument('--new', type=Path, required=True)
    make.add_argument('--output', type=Path, required=True)
    make.add_argument('--no-gzip-wrap', action='store_true')
    apply = commands.add_parser('apply')
    apply.add_argument('--base', type=Path, required=True)
    apply.add_argument('--patch', type=Path, required=True)
    apply.add_argument('--output', type=Path, required=True)
    view = commands.add_parser('show')
    view.add_argument('file', type=Path)
    publish = commands.add_parser('release')
    publish.add_argument('--image', type=Path, required=True)
    publish.add_argument('--version', required=True)
    publish.add_argument('--repo', help='unused with --base-image; kept so that an older workflow file still works')
    publish.add_argument('--base-image', type=Path, action='append', help='a base chosen by fork_patches.py; repeat')
    publish.add_argument('--output', type=Path, required=True)
    publish.add_argument('--bases', type=int, default=3)
    publish.add_argument('--max-ratio', type=float, default=0.30)
    publish.add_argument('--no-gzip-wrap', action='store_true')
    args = parser.parse_args()
    try:
        if args.command == 'make':
            began = time.time()
            header = verified_patch(args.old, args.new, args.output, gzip_wrap=not args.no_gzip_wrap)
            kinds = {}
            for e in header['entries']:
                if e['type'] == 'file':
                    kinds[e['source']] = kinds.get(e['source'], 0) + 1
            log(f'{args.output}: {args.output.stat().st_size} bytes, {header["from"]} -> {header["to"]}, '
                f'{kinds}, verified, {time.time() - began:.1f} s')
        elif args.command == 'apply':
            apply_patch(args.base, args.patch, args.output)
            log(f'{args.output}: built')
        elif args.command == 'show':
            print(json.dumps(show(args.file), indent=1))
        else:
            if not args.base_image and not args.repo:
                raise SystemExit('fork_delta.py release: give --base-image (or the old --repo)')
            release(args.image, args.version, args.repo, args.output, args.bases, args.max_ratio, not args.no_gzip_wrap,
                    base_images=args.base_image)
    except DeltaError as error:
        raise SystemExit(f'fork_delta.py: {error}')


if __name__ == '__main__':
    main()

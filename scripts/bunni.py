#!/usr/bin/env python3
"""Bunni's release studio: a pretty menu in front of scripts/fork_ship.sh.

    scripts/bunni.py

Arrow keys and Enter. Everything it does goes through scripts/fork_ship.sh (or a read-only `gh api` call), so the
same checks and confirmations apply; it only adds colour, a live view of the release run and fewer things to
remember. Standard library only (the python3 of Xcode's command-line tools is enough).

Animations stop while the terminal window is in the background, and when BUNNI_CALM=1 is set. NO_COLOR is honoured.
Ghostty gets a few extras: a progress bar in the tab, clickable links and a notification when a run ends.
"""
from __future__ import annotations

import json
import math
import os
from pathlib import Path
import random
import re
import select
import shutil
import signal
import subprocess
import sys
import threading
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = os.environ.get('FORK_REPO', 'ayyneya/recall-bnuy')
SHIP = os.environ.get('BUNNI_SHIP', str(HERE/'fork_ship.sh'))
DEMO = '--demo' in sys.argv  # pretend commands and a pretend GitHub: nothing leaves this Mac
WORKFLOW = 'fork-release.yml'
FPS = 15

# ── colours: Bunni's dark "Pastel" theme (app/Sources/Bunni/BunniLook.swift) ──────────────────────────────────────
BG = (0x1B, 0x11, 0x20)
BG2 = (0x2A, 0x15, 0x30)  # the bottom of the window: the background is a soft vertical gradient
CARD = (0x2A, 0x1A, 0x2F)
SOFT = (0x47, 0x21, 0x3A)
PINK = (0xFF, 0x5C, 0x93)
LIGHT = (0xFF, 0x8F, 0xB8)
BLUSH = (0xFF, 0xC4, 0xDC)
LAVENDER = (0xC7, 0x9B, 0xFF)
PEACH = (0xFF, 0xB3, 0x8A)
MINT = (0x7E, 0xE0, 0xB5)
RED = (0xFF, 0x6B, 0x7F)
TEXT = (0xFF, 0xEE, 0xF5)
DIM = (0xB0, 0x8A, 0xA0)
FAINT = (0x6A, 0x4A, 0x60)
GRADIENT = [PINK, LIGHT, LAVENDER, LIGHT, PINK, PEACH, PINK]

ENV_TERM = os.environ.get('TERM_PROGRAM', '')
GHOSTTY = ENV_TERM == 'ghostty' or 'ghostty' in os.environ.get('TERM', '')
TRUECOLOR = (os.environ.get('COLORTERM', '').lower() in ('truecolor', '24bit')
             or ENV_TERM in ('ghostty', 'iTerm.app', 'WezTerm', 'vscode') or 'kitty' in os.environ.get('TERM', ''))
NO_COLOR = bool(os.environ.get('NO_COLOR'))
CALM = os.environ.get('BUNNI_CALM', '') not in ('', '0')


def mix(a, b, f):
    f = max(0.0, min(1.0, f))
    return (round(a[0] + (b[0] - a[0])*f), round(a[1] + (b[1] - a[1])*f), round(a[2] + (b[2] - a[2])*f))


def along(colors, f):
    """A colour at position f (0..1, wrapping) of a looping gradient."""
    f = f % 1.0
    n = len(colors) - 1
    i = min(int(f*n), n - 1)
    return mix(colors[i], colors[i + 1], f*n - i)


def xterm256(c):
    def level(v):
        return 0 if v < 48 else 1 if v < 115 else (v - 35)//40
    r, g, b = (level(v) for v in c)
    cube = 16 + 36*r + 6*g + b
    grey = sum(c)//3
    if max(c) - min(c) < 12:
        return 232 + min(23, max(0, (grey - 8)//10))
    return cube


def sgr(fg, bg, bold):
    if NO_COLOR:
        return '\x1b[0;1m' if bold else '\x1b[0m'
    if TRUECOLOR:
        code = f'\x1b[0;38;2;{fg[0]};{fg[1]};{fg[2]};48;2;{bg[0]};{bg[1]};{bg[2]}'
    else:
        code = f'\x1b[0;38;5;{xterm256(fg)};48;5;{xterm256(bg)}'
    return code + (';1m' if bold else 'm')


# ── the drawing surface: a grid of cells, written out row by row, only where it changed ───────────────────────────
class Grid:
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.cells = [[(' ', TEXT, mix(BG, BG2, y/max(1, h - 1)), False) for _ in range(w)] for y in range(h)]
        self.links = {}

    def put(self, y, x, text, fg=TEXT, bg=None, bold=False):
        if not 0 <= y < self.h:
            return x
        row = self.cells[y]
        for ch in text:
            if 0 <= x < self.w:
                row[x] = (ch, fg, bg if bg is not None else row[x][2], bold)
            x += 1
        return x

    def paint(self, y, x, text, color_at, bg=None, bold=False):
        """Text with a colour per character: color_at(i) gives the colour of character i."""
        for i, ch in enumerate(text):
            self.put(y, x + i, ch, color_at(i), bg, bold)
        return x + len(text)

    def under(self, y):
        """The background of row y, as the gradient left it."""
        return mix(BG, BG2, y/max(1, self.h - 1))

    def fill(self, y, x, w, h, bg):
        for yy in range(y, y + h):
            if 0 <= yy < self.h:
                for xx in range(max(0, x), min(self.w, x + w)):
                    self.cells[yy][xx] = (' ', TEXT, bg, False)

    def link(self, y, x, url, text, fg=LIGHT, bg=None):
        """Clickable text in terminals that know OSC 8 (Ghostty, iTerm); plain text elsewhere."""
        self.links[(y, x)] = (url, len(text))
        return self.put(y, x, text, fg, bg)

    def row(self, y):
        out, last = [], None
        links = {x: v for (yy, x), v in self.links.items() if yy == y}
        end_link = -1
        for x, (ch, fg, bg, bold) in enumerate(self.cells[y]):
            if x in links and (GHOSTTY or ENV_TERM in ('iTerm.app', 'WezTerm')):
                url, n = links[x]
                out.append(f'\x1b]8;;{url}\x1b\\')
                end_link = x + n
            if x == end_link:
                out.append('\x1b]8;;\x1b\\')
            key = (fg, bg, bold)
            if key != last:
                out.append(sgr(fg, bg, bold))
                last = key
            out.append(ch)
        if end_link >= self.w:
            out.append('\x1b]8;;\x1b\\')
        return ''.join(out)


def box(g, y, x, w, h, t, title='', bg=CARD, glow=0.0):
    """A rounded card with a slowly turning gradient border."""
    g.fill(y, x, w, h, bg)
    perimeter = 2*(w + h)

    def edge(i):
        c = along(GRADIENT, i/perimeter - t*0.08)
        return mix(c, FAINT, 0.55 - glow*0.5)
    for i in range(1, w - 1):
        g.put(y, x + i, '─', edge(i), bg)
        g.put(y + h - 1, x + i, '─', edge(w + h + (w - i)), bg)
    for j in range(1, h - 1):
        g.put(y + j, x, '│', edge(2*w + h + (h - j)), bg)
        g.put(y + j, x + w - 1, '│', edge(w + j), bg)
    g.put(y, x, '╭', edge(0), bg)
    g.put(y, x + w - 1, '╮', edge(w), bg)
    g.put(y + h - 1, x, '╰', edge(2*w + h), bg)
    g.put(y + h - 1, x + w - 1, '╯', edge(w + h), bg)
    if title:
        g.put(y, x + 2, ' ', TEXT, bg)
        g.paint(y, x + 3, title, lambda i: along(GRADIENT, i/24 - t*0.15), bg, True)
        g.put(y, x + 3 + len(title), ' ', TEXT, bg)


def clip(text, n):
    return text if len(text) <= n else text[:max(0, n - 1)] + '…'


# ── the bunny and the title ──────────────────────────────────────────────────────────────────────────────────────
LETTERS = {
    'B': ['████▄', '█   █', '████▄', '█   █', '████▀'],
    'U': ['█   █', '█   █', '█   █', '█   █', '▀███▀'],
    'N': ['█▄  █', '██▄ █', '█ ▀▄█', '█  ▀█', '█   █'],
    'I': ['███', ' █ ', ' █ ', ' █ ', '███'],
}


def title_rows():
    rows = ['', '', '', '', '']
    for ch in 'BUNNI':
        for i in range(5):
            rows[i] += LETTERS[ch][i] + ' '
    return [r.rstrip() for r in rows]


TITLE = title_rows()


FACES = {  # eyes, mouth
    'happy': ('o', '\\_/'), 'proud': ('^', '\\_/'), 'busy': ('o', '-o-'), 'sad': (';', '.-.'), 'sleep': ('-', ' ~ '),
}


def bunny(t, mood='happy'):
    """Five lines of bunny, 11 wide. Blinks now and then, wiggles its ears, and the face follows the mood."""
    eye, mouth = FACES[mood]
    if (t % 4.3) < 0.14 and mood not in ('sleep', 'sad'):
        eye = '-'
    if (t % 6.0) < 0.5 or (mood == 'proud' and int(t*3) % 2):
        ears = [' (\\     /) ', '  \\\\   //  ']
    else:
        ears = ['(\\       /)', ' \\\\     // ']
    return ears + [f'( {eye}  .  {eye} )', f'(   {mouth}   )', ' (")___(") ']


def draw_bunny(g, y, x, t, mood):
    hop = 0
    if not CALM:
        if mood == 'proud':
            hop = 1 if int(t*4) % 2 else 0
        elif mood == 'busy':
            hop = 1 if (t % 1.2) < 0.25 else 0
    rows = bunny(t, mood)
    for r, line in enumerate(rows):
        for i, ch in enumerate(line):
            if ch == ' ':
                continue
            color = mix(BLUSH, LIGHT, (i + r)/14)
            if r == 2 and ch not in '()':
                color = PINK if ch == '.' else TEXT
            if r == 3 and ch not in '()':
                color = PINK
            g.put(y + r + 1 - hop, x + i, ch, color, None, r == 2)
    # A little heart floats up now and then.
    age = (t % 7.5) - 5.5
    if 0 <= age < 1.6 and mood in ('happy', 'proud'):
        hx, hy = x + 11 + int(age*2), y + 1 - int(age*1.6)
        if hy >= 0:
            g.put(hy, hx, '♥', mix(PINK, g.under(hy), max(0.0, age - 0.6)), None, True)


SPARKS = '·⋆✧✦✧⋆'


def header(g, y, x, w, t, mood='happy', subtitle="release studio · Bunni's fork of Recall"):
    """Bunny, the big shimmering BUNNI with a soft shadow, twinkling sparkles. Six rows."""
    draw_bunny(g, y - 1, x, t, mood)
    tx = x + 15
    width = len(TITLE[0])
    sweep = (t*0.35) % 1.6 - 0.3
    for r, line in enumerate(TITLE):
        def col(i, r=r):
            base = along(GRADIENT, i/width*0.9 - t*0.05 + r*0.02)
            shine = max(0.0, 1 - abs(i/width - sweep)*7)
            return mix(base, (255, 250, 252), shine*0.75)
        for i, ch in enumerate(line):
            if ch != ' ':
                g.put(y + r, tx + i, ch, col(i), None, True)
    g.paint(y + 5, tx, subtitle,
            lambda i: mix(DIM, LIGHT, 0.5 + 0.5*math.sin(i*0.25 - t*1.5)))
    spots = [(0, tx + width + 3), (2, tx + width + 7), (4, tx + width + 2), (1, x + w - 4), (3, x + w - 7),
             (5, x + w - 2), (0, x + w - 12), (4, x + w - 15)]
    for n, (sy, sx) in enumerate(spots):
        if sx < x + w - 1:
            phase = (t*1.3 + n*0.77) % len(SPARKS)
            ch = SPARKS[int(phase)]
            g.put(y + sy, sx, ch, mix(g.under(y + sy), along(GRADIENT, n/8), abs(math.sin(t*1.1 + n))))
    # A few stars drifting slowly from right to left behind everything.
    for n in range(6):
        sx = x + w - 1 - int((t*(1.5 + n*0.4) + n*17) % max(1, w - width - 20))
        sy = y + (n*2) % 6
        if sx > tx + width + 1:
            g.put(sy, sx, '·', mix(g.under(sy), LAVENDER, 0.35 + 0.15*math.sin(t + n)))


def ants(g, y, x, w, t):
    """The marching-ants rule from Bunni's Discord card, in gradient."""
    for i in range(w):
        on = (i + int(t*8)) % 4 < 2
        c = along(GRADIENT, i/max(1, w) - t*0.1)
        g.put(y, x + i, '━' if on else '─', c if on else mix(c, BG, 0.65))


SPIN = '⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏'


def spinner(t):
    return SPIN[int(t*12) % len(SPIN)]


def bar(g, y, x, w, f, t, error=False):
    """A smooth gradient progress bar with a moving shine; a little bunny rides on its tip."""
    f = max(0.0, min(1.0, f))
    full = f*w
    for i in range(w):
        if i < int(full):
            c = RED if error else along(GRADIENT, i/w*0.6 - t*0.2)
            shine = max(0.0, 1 - abs(i - ((t*18) % (w + 20) - 10))/5)
            g.put(y, x + i, '█', mix(c, (255, 255, 255), shine*0.45))
        elif i == int(full) and full < w:
            part = '▏▎▍▌▋▊▉'[min(6, int((full - int(full))*7))]
            g.put(y, x + i, part, RED if error else LIGHT)
        else:
            g.put(y, x + i, '─', FAINT)
    tip = x + min(w - 1, int(full))
    if not error:
        hop = 1 if (int(t*3) % 2 and f < 1) else 0
        g.put(y - 1 - hop, tip - 1, '(\\/)', BLUSH)


# ── GitHub, git and fork_ship.sh ─────────────────────────────────────────────────────────────────────────────────
def gh(path):
    out = subprocess.run(['gh', 'api', path], capture_output=True, text=True, timeout=40)
    if out.returncode:
        said = (out.stderr or out.stdout).strip().splitlines()
        raise RuntimeError(said[-1] if said else 'gh failed')
    return json.loads(out.stdout)


def players_version(tag):
    m = re.fullmatch(r'v?(\d+\.\d+\.\d+)-bunni(?:\.(\d+))?', tag or '')
    if not m:
        return tag or '?'
    return m.group(1) + ('.' + m.group(2) if m.group(2) else '')


def ago(stamp):
    try:
        then = time.mktime(time.strptime(stamp[:19], '%Y-%m-%dT%H:%M:%S')) - time.timezone
    except (TypeError, ValueError):
        return ''
    s = max(0, time.time() - then)
    for size, name in ((86400, 'day'), (3600, 'hour'), (60, 'minute')):
        if s >= size:
            n = int(s//size)
            return f'{n} {name}{"s" if n != 1 else ""} ago'
    return 'just now'


def git(*args):
    out = subprocess.run(['git', '-C', str(ROOT), *args], capture_output=True, text=True)
    return out.stdout.strip() if out.returncode == 0 else ''


JOBS = [  # name in the workflow, what it is called here, rough share of a run's time
    ('plan', 'Plan', 1), ('merge', 'Merge Recall', 3), ('repair', 'Repair by Claude', 6), ('guard', 'Safety check', 1),
    ('build', 'Build', 12), ('claim', 'Claim the version', 1), ('sign', 'Sign', 4), ('smoke', 'Launch test', 3),
    ('patches', 'Small updates', 7), ('verify', 'Verify', 3), ('release', 'Publish', 2), ('report', 'Report', 1),
]


def run_progress(jobs):
    """0..1 for a run from its jobs: finished and skipped jobs count whole, a running one by its steps."""
    by = {j.get('name'): j for j in jobs}
    total = done = 0.0
    for name, _, weight in JOBS:
        j = by.get(name)
        total += weight
        if not j:
            continue
        if j.get('status') == 'completed':
            done += weight
        elif j.get('status') == 'in_progress':
            steps = j.get('steps') or []
            finished = sum(1 for s in steps if s.get('status') == 'completed')
            done += weight*(finished/len(steps) if steps else 0.1)
    return done/total if total else 0.0


class Store:
    """Live facts for the home screen, fetched in the background."""

    def __init__(self, wake):
        self.wake = wake
        self.lock = threading.Lock()
        self.live = None
        self.prepared = []
        self.pulled = []
        self.active = None
        self.error = ''
        self.loaded = False
        self.branch = ''
        self.when = 0.0

    def refresh(self):
        threading.Thread(target=self._fetch, daemon=True).start()

    def _fetch(self):
        live, prepared, pulled, active, error = None, [], [], None, ''
        if DEMO:
            time.sleep(0.8)
            with self.lock:
                self.live, self.prepared, self.pulled, self.active, self.error = demo_releases()
                self.branch, self.loaded, self.when = 'bnuy · demo', True, time.monotonic()
            self.wake()
            return
        try:
            releases = gh(f'repos/{REPO}/releases?per_page=30')
            for r in releases:
                if r.get('draft'):
                    continue
                if (r.get('name') or '').startswith('[pulled]'):
                    pulled.append(r)
                elif r.get('prerelease'):
                    prepared.append(r)
            try:
                live = gh(f'repos/{REPO}/releases/latest')
            except RuntimeError:
                live = None
            runs = gh(f'repos/{REPO}/actions/workflows/{WORKFLOW}/runs?per_page=5').get('workflow_runs', [])
            active = next((r for r in runs if r.get('status') in ('queued', 'in_progress', 'waiting', 'pending')), None)
        except FileNotFoundError:
            error = 'gh is not installed (brew install gh), so I cannot see GitHub.'
        except Exception as e:  # noqa: BLE001 - shown on the card, never fatal
            error = str(e) or 'GitHub did not answer.'
        branch = git('rev-parse', '--abbrev-ref', 'HEAD')
        dirty = bool(git('status', '--porcelain'))
        with self.lock:
            self.live, self.prepared, self.pulled, self.active, self.error = live, prepared, pulled, active, error
            self.branch = branch + (' · uncommitted changes' if dirty else '') if branch else ''
            self.loaded = True
            self.when = time.monotonic()
        self.wake()


class Job:
    """A fork_ship.sh command running in the background; its output collected line by line."""

    def __init__(self, args, answer, wake):
        self.args, self.lines, self.rc, self.run_id, self.wake = args, [], None, None, wake
        self.proc = None
        threading.Thread(target=self._go, args=(answer,), daemon=True).start()

    def _go(self, answer):
        env = dict(os.environ, GH_PAGER='', PAGER='cat', NO_COLOR='1', GH_NO_UPDATE_NOTIFIER='1')
        try:
            me = str(Path(__file__).resolve())
            command = [sys.executable, me, '--fake-ship', *self.args] if DEMO else [SHIP, *self.args]
            self.proc = subprocess.Popen(command, cwd=str(ROOT), stdin=subprocess.PIPE,
                                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env,
                                         start_new_session=True)
        except OSError as e:
            self.lines.append(f'Could not start {SHIP}: {e}')
            self.rc = 127
            self.wake()
            return
        try:
            self.proc.stdin.write(answer)
            self.proc.stdin.close()
        except OSError:
            pass
        for line in self.proc.stdout:
            line = re.sub(r'\x1b\[[0-9;?]*[A-Za-z]', '', line.rstrip('\n'))
            if '\r' in line:  # a line redrawn in place: keep what it ended as
                self.lines.extend(p for p in line.split('\r')[-1:] if p.strip())
            else:
                self.lines.append(line)
            m = re.search(r'/actions/runs/(\d+)', line)
            if m:
                self.run_id = m.group(1)
            self.wake()
        self.rc = self.proc.wait()
        self.wake()

    def stop(self):
        if self.proc and self.rc is None:
            try:
                os.killpg(self.proc.pid, signal.SIGTERM)
            except OSError:
                pass


# ── demo: a pretend GitHub and a pretend fork_ship.sh ───────────────────────────────────────────────────────────
def stamp(seconds_ago):
    return time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(time.time() - seconds_ago))


def demo_releases():
    asset = {'download_count': 42}
    live = {'tag_name': 'v1.6.7-bunni.6', 'name': 'Recall (Bunni) 1.6.7.6', 'published_at': stamp(26*3600),
            'html_url': 'https://github.com/ayyneya/recall-bnuy/releases', 'assets': [asset, asset]}
    prepared = [{'tag_name': 'v1.6.7-bunni.7', 'name': 'Recall (Bunni) 1.6.7.7', 'prerelease': True,
                 'created_at': stamp(3*3600)}]
    return live, prepared, [], None, ''


DEMO_TIMES = {'plan': 3, 'merge': 5, 'repair': 0, 'guard': 2, 'build': 12, 'claim': 1, 'sign': 5, 'smoke': 4,
              'patches': 7, 'verify': 4, 'release': 3, 'report': 2}
DEMO_STEPS = {'build': ['Check out', 'Install the tools', 'Build the app', 'Strip and pack'],
              'sign': ['Unlock the certificate', 'Sign the app', 'Check the leaf pin', 'Checksum the image'],
              'patches': ['Fetch the bases', 'Make the small updates', 'Legacy update test'],
              'verify': ['Compare trees', 'Kind contract', 'The doctor']}


def demo_run(start, kind, fail):
    """A run as GitHub would describe it, `now - start` seconds in. The Mac jobs first wait for a runner."""
    elapsed = time.time() - start
    clock, jobs, status, conclusion = 0.0, [], 'in_progress', None
    for name, _, _ in JOBS:
        length = DEMO_TIMES[name]
        skipped = (name in ('merge', 'repair') and kind != 'recall') or (name == 'repair') or \
                  (name in ('claim', 'release') and kind not in ('fix', 'small', 'big', 'recall'))
        wait = 4 if name == 'sign' else 0
        job = {'name': name, 'created_at': stamp(elapsed - clock + 120 if wait else elapsed - clock), 'steps': []}
        if skipped:
            if elapsed >= clock:
                job.update(status='completed', conclusion='skipped')
                jobs.append(job)
            continue
        if elapsed < clock:
            break
        if elapsed < clock + wait:
            job.update(status='queued')
            jobs.append(job)
            break
        begin = clock + wait
        if fail and name == 'sign':
            job.update(status='completed', conclusion='cancelled', started_at=stamp(elapsed - begin),
                       completed_at=stamp(elapsed - begin))
            jobs.append(job)
            status, conclusion = 'completed', 'failure'
            break
        if elapsed < begin + length:
            names = DEMO_STEPS.get(name, ['Working'])
            k = int((elapsed - begin)/length*len(names))
            steps = [{'name': n, 'status': 'completed' if i < k else 'in_progress' if i == k else 'queued'}
                     for i, n in enumerate(names)]
            job.update(status='in_progress', steps=steps)
            jobs.append(job)
            break
        job.update(status='completed', conclusion='success', started_at=stamp(elapsed - begin),
                   completed_at=stamp(elapsed - begin - length))
        jobs.append(job)
        clock = begin + length
    else:
        status, conclusion = 'completed', 'success'
    return {'status': status, 'conclusion': conclusion}, jobs


def fake_ship(args):
    """What fork_ship.sh would print, without touching git or GitHub."""
    verb = args[0] if args else ''
    say = print
    if verb == 'plan':
        time.sleep(1.2)
        kind = args[1] if len(args) > 1 else 'small'
        say('Version   1.6.7-bunni.7  (players see 1.6.7.7)   [demo]')
        say(f'Kind      {kind}')
        say('Commits   3 since v1.6.7-bunni.6')
        say('  eb30b12 Release: follow Recall\'s releases')
        say('  4928b2f Release: publish the disk image unsigned again')
        say('  a942676 Mac checks: clear quarantine on a scratch copy')
        say('Small updates for 1.6.7.4, 1.6.7.5 and 1.6.7.6 (about 20 KB each)')
        say('Everyone older gets the full image (251 MB)')
        if '--prepare' in args:
            say('Prepared: players see nothing until you let it out')
        return 0
    if verb == 'status':
        time.sleep(1.0)
        for line in ('Live      v1.6.7-bunni.6  Recall (Bunni) 1.6.7.6   [demo]', 'Prepared  v1.6.7-bunni.7',
                     'Pulled    none', '', 'What each installed version gets:',
                     '  1.6.7.5  small update   20 KB   ok', '  1.6.7.4  small update   733 KB  ok',
                     '  1.6.7.3  full image     251 MB  ok', '', 'The doctor: every version reads the page right. ok'):
            say(line)
        return 0
    if verb in ('fix', 'small', 'big', 'recall', 'try'):
        sys.stdin.read()
        say('Checking the branch… ok')
        time.sleep(0.6)
        say('Waiting for the push check… passed')
        time.sleep(0.6)
        say('Started. Following https://github.com/ayyneya/recall-bnuy/actions/runs/0  [demo]')
        return 0
    time.sleep(1.0)
    say({'promote': 'v1.6.7-bunni.7 is live.  [demo]', 'pull': 'Pulled v1.6.7-bunni.6. Latest is v1.6.7-bunni.5 '
         'again. 42 downloads so far.  [demo]'}.get(verb, 'Changed the page of v1.6.7-bunni.6.  [demo]'))
    return 0


# ── screens ──────────────────────────────────────────────────────────────────────────────────────────────────────
class Screen:
    animated = True

    def __init__(self, app):
        self.app = app

    def draw(self, g, t):
        raise NotImplementedError

    def key(self, k):
        pass

    def tick(self):
        pass

    def frame(self, g, t, title, mood='happy'):
        """Header, rule and an empty content area; returns (x, y, w) of the area."""
        w = min(g.w - 4, 84)
        x = (g.w - w)//2
        if DEMO:
            g.put(0, g.w - 26, ' DEMO · nothing is real ', BG, PEACH, True)
        roomy = g.h >= 30
        top = 1 if roomy else 0
        header(g, top, x, w, t, mood)
        rule = top + 7 if roomy else top + 6
        ants(g, rule, x, w, t)
        if title:
            g.paint(rule + 1, x, f'  {title}', lambda i: mix(TEXT, LIGHT, i/40), None, True)
        return x, rule + (3 if roomy else 2), w

    def footer(self, g, hints):
        y = g.h - 1
        g.fill(y, 0, g.w, 1, CARD)
        x = 2
        for keyname, what in hints:
            x = g.put(y, x, f' {keyname} ', BG, LIGHT, True)
            x = g.put(y, x, f' {what}   ', DIM, CARD)
        if not self.app.focused:
            g.put(y, g.w - 26, 'zz… resting in background', FAINT, CARD)


class Menu(Screen):
    def __init__(self, app):
        super().__init__(app)
        self.pick = 0
        self.moved = 0.0

    def items(self):
        s = self.app.store
        out = [
            ('✦', 'Release an update', 'a fix, a small or a big update', self.release),
            ('✧', 'Practice run', 'everything except publishing', self.practice),
            ('↻', 'Follow Recall now', "build Bunni on Recall's latest release", self.recall),
            ('◈', 'Status & health', 'what is live, what each version downloads', self.status),
        ]
        if s.active:
            out.insert(0, ('●', 'Watch the running release', 'a run is going on GitHub right now', self.watch))
        out += [
            ('▲', 'Let a prepared one out', 'promote: players get it', self.promote),
            ('▼', 'Take the live one back', 'pull: the one before is offered again', self.pull),
            ('✎', "Change the live release's line", 'the line players read', self.note),
            ('!', 'Known-issue line', 'a heads-up with no update', self.issue),
            ('×', 'Bye', 'see you soon', self.app.quit),
        ]
        return out

    def draw(self, g, t):
        x, y, w = self.frame(g, t, '', 'sleep' if not self.app.focused else 'happy')
        self.live_card(g, x, y - 1, w, t)
        items = self.items()
        self.pick = min(self.pick, len(items) - 1)
        top = y + 5
        room = max(1, g.h - 2 - top)
        first = max(0, self.pick - room + 1)
        for i, (icon, name, what, _) in enumerate(items):
            yy = top + i - first
            if yy < top:
                continue
            if yy >= g.h - 1:
                break
            if i == self.pick:
                for xx in range(x, x + w):  # a pill that fades out to the right
                    g.put(yy, xx, ' ', TEXT, mix(SOFT, g.under(yy), max(0.0, (xx - x - w*0.55)/(w*0.45))))
                pulse = 0.5 + 0.5*math.sin(t*5)
                g.put(yy, x, '▌', along(GRADIENT, t*0.2))
                g.put(yy, x + 2, '❯', mix(PINK, BLUSH, pulse), None, True)
                g.put(yy, x + 4, icon, along(GRADIENT, t*0.3), None, True)
                g.paint(yy, x + 6, name, lambda k: along(GRADIENT, k/30 - t*0.3), None, True)
                shown = clip(what, w - 42)[:max(0, int((t - self.moved)*70))]
                g.put(yy, x + 40, shown, BLUSH)
            else:
                g.put(yy, x + 4, icon, FAINT)
                g.put(yy, x + 6, name, TEXT if name != 'Bye' else DIM)
                g.put(yy, x + 40, clip(what, w - 42), FAINT)
        self.footer(g, [('↑↓', 'move'), ('enter', 'choose'), ('r', 'refresh'), ('q', 'quit')])

    def live_card(self, g, x, y, w, t):
        s = self.app.store
        box(g, y, x, w, 5, t, 'Right now')
        lx = x + 3
        with s.lock:
            if not s.loaded:
                dots = '.'*(int(t*3) % 4)
                g.put(y + 2, lx, f'{spinner(t)} asking GitHub{dots}', LIGHT, CARD)
                return
            if s.error:
                g.put(y + 1, lx, '✗ ', RED, CARD)
                g.put(y + 1, lx + 2, clip(s.error, w - 8), TEXT, CARD)
                g.put(y + 2, lx, 'Check that you are signed in: gh auth status', DIM, CARD)
            else:
                live = s.live
                g.put(y + 1, lx, 'Live     ', DIM, CARD)
                if live:
                    downloads = sum(a.get('download_count', 0) for a in live.get('assets', []))
                    name = players_version(live.get('tag_name'))
                    xx = g.link(y + 1, lx + 9, live.get('html_url', ''), name, PINK, CARD)
                    when = ago(live.get('published_at'))
                    g.put(y + 1, xx, f'  {live.get("tag_name")} · {when} · {downloads} downloads', TEXT, CARD)
                else:
                    g.put(y + 1, lx + 9, 'nothing live', TEXT, CARD)
                prepared = ', '.join(players_version(r['tag_name']) for r in s.prepared) or 'none'
                g.put(y + 2, lx, 'Waiting  ', DIM, CARD)
                if s.prepared:
                    prepared += '  (prepared, players do not see these yet)'
                g.put(y + 2, lx + 9, clip(prepared, w - 14), TEXT, CARD)
                g.put(y + 3, lx, 'Running  ', DIM, CARD)
                if s.active:
                    g.put(y + 3, lx + 9, spinner(t) + ' ', PINK, CARD)
                    g.put(y + 3, lx + 11, clip(f'a release run started {ago(s.active.get("created_at"))}', w - 16),
                          TEXT, CARD)
                else:
                    g.put(y + 3, lx + 9, 'nothing, all calm', TEXT, CARD)
            if s.branch:
                g.put(y + 4, x + w - len(s.branch) - 4, f' {s.branch} ', DIM, CARD)

    def key(self, k):
        items = self.items()
        if k in ('up', 'k', 'down', 'j', 'tab'):
            self.moved = self.app.clock()
        if k in ('up', 'k'):
            self.pick = (self.pick - 1) % len(items)
        elif k in ('down', 'j', 'tab'):
            self.pick = (self.pick + 1) % len(items)
        elif k == 'enter':
            items[self.pick][3]()
        elif k == 'r':
            self.app.store.refresh()
        elif k in ('q', 'esc'):
            self.app.quit()
        elif k.isdigit() and 1 <= int(k) <= len(items):
            self.pick = int(k) - 1
            items[self.pick][3]()

    # The flows.
    def release(self):
        self.app.push(Kinds(self.app, practice=False))

    def practice(self):
        self.app.push(Kinds(self.app, practice=True))

    def recall(self):
        self.app.push(Review(self.app, 'recall', '', practice=False, prepare=False, urgent=False))

    def status(self):
        self.app.push(Output(self.app, 'Status & health', ['status'], '', celebrate=False))

    def watch(self):
        active = self.app.store.active
        if active:
            self.app.push(Run(self.app, 'The running release', None, run_id=str(active['id'])))

    def promote(self):
        s = self.app.store
        choices = [(r['tag_name'], f'{players_version(r["tag_name"])} · prepared {ago(r.get("created_at"))}')
                   for r in s.prepared]
        choices += [(r['tag_name'], f'{players_version(r["tag_name"])} · pulled earlier, be careful') for r in s.pulled]
        if not choices:
            self.app.push(Message(self.app, 'Nothing to let out', 'There is no prepared release right now.'))
            return
        self.app.push(Choose(self.app, 'Which one should players get?', choices,
                             lambda tag: self.app.push(Confirm(
                                 self.app, f'Let {players_version(tag)} out', 'promote',
                                 f'Players will be offered {tag}.', ['promote', tag], 'promote\n'))))

    def pull(self):
        live = self.app.store.live
        if not live:
            self.app.push(Message(self.app, 'Nothing to take back', 'There is no live release right now.'))
            return
        tag = live['tag_name']
        self.app.push(Confirm(self.app, f'Take {players_version(tag)} back', 'pull',
                              f'{tag} stops being offered and the release before it is offered again. '
                              'Players who already updated keep it.', ['pull'], ''))

    def note(self):
        self.app.push(Ask(self.app, "The live release's new line", 'The line players read (8 to 120 characters)',
                          lambda line: self.app.push(Output(self.app, 'Changing the line', ['note', line], ''))))

    def issue(self):
        self.app.push(Choose(self.app, 'Known-issue line', [
            ('set', 'Show a heads-up line on the live release'),
            ('clear', 'Remove the heads-up line'),
        ], self._issue))

    def _issue(self, what):
        if what == 'clear':
            self.app.push(Output(self.app, 'Removing the heads-up', ['issue', '--clear'], ''))
        else:
            self.app.push(Ask(self.app, 'Known-issue line', 'One line, like: Theme editor can close. Fix soon.',
                              lambda line: self.app.push(Output(self.app, 'Adding the heads-up', ['issue', line], ''))))


KINDS = [
    ('fix', 'Fix', 'something was broken and now works · quiet, a button in the footer'),
    ('small', 'Small', 'a few fixes or a small improvement · the update prompt once'),
    ('big', 'Big', 'a feature worth showing · the update prompt, then What\'s New'),
]


class Kinds(Screen):
    def __init__(self, app, practice):
        super().__init__(app)
        self.practice = practice
        self.kinds = KINDS + ([('recall', 'Recall', "Recall's latest release, merged into Bunni")] if practice else [])
        self.pick = 1

    def draw(self, g, t):
        x, y, w = self.frame(g, t, 'Practice run: which kind?' if self.practice else 'Which kind of update?')
        for i, (_, name, what) in enumerate(self.kinds):
            yy = y + i*3
            sel = i == self.pick
            box(g, yy, x, w, 3, t if sel else 0, '', SOFT if sel else CARD, 1.0 if sel else 0.0)
            g.put(yy + 1, x + 3, '❯' if sel else ' ', PINK, SOFT if sel else CARD, True)
            if sel:
                g.paint(yy + 1, x + 5, name, lambda k: along(GRADIENT, k/8 - t*0.3), SOFT, True)
            else:
                g.put(yy + 1, x + 5, name, TEXT, CARD, True)
            g.put(yy + 1, x + 14, clip(what, w - 17), BLUSH if sel else DIM, SOFT if sel else CARD)
        g.put(y + len(self.kinds)*3 + 1, x + 2, 'Not sure? Pick Small.', FAINT)
        self.footer(g, [('↑↓', 'move'), ('enter', 'next'), ('esc', 'back')])

    def key(self, k):
        if k in ('up', 'k'):
            self.pick = (self.pick - 1) % len(self.kinds)
        elif k in ('down', 'j', 'tab'):
            self.pick = (self.pick + 1) % len(self.kinds)
        elif k == 'esc':
            self.app.pop()
        elif k == 'enter':
            kind = self.kinds[self.pick][0]
            if kind == 'recall':
                self.app.replace(Review(self.app, 'recall', '', practice=True, prepare=False, urgent=False))
            else:
                self.app.replace(Ask(self.app, 'The line players read', 'One line, 8 to 120 characters. Like: '
                                     'Fixed the theme editor closing by itself',
                                     lambda line: self.app.replace(Options(self.app, kind, line, self.practice)),
                                     lo=8, hi=120))


class Ask(Screen):
    def __init__(self, app, title, hint, done, lo=1, hi=500):
        super().__init__(app)
        self.title, self.hint, self.done, self.lo, self.hi = title, hint, done, lo, hi
        self.text = ''

    def draw(self, g, t):
        x, y, w = self.frame(g, t, self.title)
        box(g, y, x, w, 5, t, 'Type it here', CARD, 0.6)
        shown = self.text[-(w - 10):]
        g.put(y + 2, x + 3, shown, TEXT, CARD)
        if int(t*2) % 2 == 0 or not self.app.focused:
            g.put(y + 2, x + 3 + len(shown), '▏', PINK, CARD, True)
        n = len(self.text.strip())
        ok = self.lo <= n <= self.hi
        count = f'{n}/{self.hi}'
        g.put(y + 4, x + w - len(count) - 4, f' {count} ', MINT if ok else (PEACH if n else FAINT), CARD)
        g.put(y + 6, x + 2, clip(self.hint, w - 4), DIM)
        if n and not ok:
            g.put(y + 7, x + 2, f'Needs {self.lo} to {self.hi} characters.', PEACH)
        self.footer(g, [('enter', 'next'), ('esc', 'back'), ('ctrl-u', 'clear')])

    def key(self, k):
        if k == 'esc':
            self.app.pop()
        elif k == 'enter':
            n = len(self.text.strip())
            if self.lo <= n <= self.hi:
                self.done(self.text.strip())
        elif k == 'backspace':
            self.text = self.text[:-1]
        elif k == 'ctrl-u':
            self.text = ''
        elif k.startswith('text:'):
            self.text += k[5:].replace('\n', ' ').replace('\r', ' ').replace('\t', ' ')


class Options(Screen):
    def __init__(self, app, kind, note, practice):
        super().__init__(app)
        self.kind, self.note, self.practice = kind, note, practice
        self.opts = [['prepare', 'Prepare first', 'players see nothing until you let it out', False],
                     ['urgent', 'Urgent', 'players are hurt right now: everyone is asked to update', False]]
        self.pick = 0

    def draw(self, g, t):
        x, y, w = self.frame(g, t, 'Anything special?')
        for i, (_, name, what, on) in enumerate(self.opts):
            yy = y + i*2
            sel = i == self.pick
            if sel:
                g.fill(yy, x, w, 1, SOFT)
            mark = '◉' if on else '○'
            g.put(yy, x + 2, mark, PINK if on else DIM, SOFT if sel else None, True)
            g.put(yy, x + 4, name, TEXT, SOFT if sel else None, sel)
            g.put(yy, x + 20, clip(what, w - 22), BLUSH if sel else FAINT, SOFT if sel else None)
        g.put(y + 5, x + 2, 'Most updates need neither. Space switches one on or off.', FAINT)
        self.footer(g, [('space', 'on/off'), ('enter', 'see the plan'), ('esc', 'back')])

    def key(self, k):
        if k in ('up', 'k', 'down', 'j', 'tab'):
            self.pick = 1 - self.pick
        elif k in (' ', 'text: '):
            self.opts[self.pick][3] = not self.opts[self.pick][3]
        elif k == 'esc':
            self.app.pop()
        elif k == 'enter':
            self.app.replace(Review(self.app, self.kind, self.note, self.practice, self.opts[0][3], self.opts[1][3]))


class Review(Screen):
    """The plan fork_ship.sh prints, then the go: type release (or Enter for a practice run)."""

    def __init__(self, app, kind, note, practice, prepare, urgent):
        super().__init__(app)
        self.kind, self.note, self.practice, self.prepare, self.urgent = kind, note, practice, prepare, urgent
        flags = (['--prepare'] if prepare else []) + (['--urgent'] if urgent else [])
        self.flags = flags
        self.plan = Job(['plan', kind] + ([note] if note else []) + flags, '', app.wake)
        self.typed = ''
        self.scroll = 0

    def draw(self, g, t):
        what = 'Practice run' if self.practice else ('Follow Recall' if self.kind == 'recall' else 'Release')
        x, y, w = self.frame(g, t, f'{what}: the plan')
        facts = [('Kind', self.kind)] + ([('Line', self.note)] if self.note else [])
        extras = [n for n, on in (('prepared first', self.prepare), ('urgent', self.urgent)) if on]
        if extras:
            facts.append(('Extras', ', '.join(extras)))
        for i, (a, b) in enumerate(facts):
            g.put(y + i, x + 2, a, DIM)
            g.put(y + i, x + 10, clip(b, w - 12), TEXT, None, True)
        top = y + len(facts) + 1
        room = max(3, g.h - top - 6)
        box(g, top, x, w, room + 2, t, 'What it will do')
        lines = self.plan.lines
        if self.plan.rc is None:
            g.put(top + 1, x + 3, f'{spinner(t)} working out the plan…', LIGHT, CARD)
        view = lines[self.scroll:self.scroll + room]
        for i, line in enumerate(view):
            g.put(top + 1 + i + (1 if self.plan.rc is None else 0), x + 3, clip(line, w - 6), TEXT, CARD)
        ask = top + room + 3
        if self.plan.rc not in (None, 0):
            g.put(ask, x + 2, '✗ The plan says no, so nothing can start. Read why above.', RED, None, True)
            self.footer(g, [('↑↓', 'scroll'), ('esc', 'back')])
            return
        if self.plan.rc is None:
            self.footer(g, [('esc', 'back')])
            return
        if self.practice:
            g.paint(ask, x + 2, 'Press enter to start the practice run. It publishes nothing.',
                    lambda i: along(GRADIENT, i/60 - t*0.2), None, True)
        else:
            g.put(ask, x + 2, 'Type ', TEXT)
            g.put(ask, x + 7, 'release', PINK, None, True)
            g.put(ask, x + 15, 'and press enter to start it:', TEXT)
            g.put(ask, x + 44, self.typed, BLUSH, SOFT, True)
            if int(t*2) % 2 == 0:
                g.put(ask, x + 44 + len(self.typed), '▏', PINK)
        self.footer(g, [('↑↓', 'scroll'), ('enter', 'start'), ('esc', 'back')])

    def key(self, k):
        if k == 'esc':
            self.plan.stop()
            self.app.pop()
        elif k in ('up', 'k') and not self.typed:
            self.scroll = max(0, self.scroll - 1)
        elif k in ('down', 'j') and not self.typed:
            self.scroll = min(max(0, len(self.plan.lines) - 3), self.scroll + 1)
        elif k == 'backspace':
            self.typed = self.typed[:-1]
        elif k.startswith('text:') and not self.practice:
            self.typed = (self.typed + k[5:])[:12]
        elif k == 'enter' and self.plan.rc == 0:
            if self.practice:
                args = ['try', self.kind] + ([self.note] if self.note else []) + self.flags
                self.app.replace(Run(self.app, 'Practice run', args, answer=''))
            elif self.typed.strip() == 'release':
                args = [self.kind] + ([self.note] if self.note else []) + self.flags
                self.app.replace(Run(self.app, 'Release', args, answer='release\n'))


class Run(Screen):
    """A release run, live: every job with its state, a progress bar, and a party at the end."""

    def __init__(self, app, title, args, answer='', run_id=None):
        super().__init__(app)
        self.title = title
        self.job = Job(args, answer, app.wake) if args else None
        self.run_id = run_id
        self.demo_start = time.time()
        self.demo_kind = args[1] if args and args[0] == 'try' and len(args) > 1 else (args[0] if args else 'small')
        self.demo_fail = bool(args and any('oops' in a.lower() for a in args))
        self.run = None
        self.jobs = []
        self.fetched = 0.0
        self.busy = False
        self.started = time.monotonic()
        self.ended = None
        self.note = ''
        self.notified = False

    def outcome(self):
        """None while going; 'success' or something else when finished."""
        if self.run and self.run.get('status') == 'completed':
            return self.run.get('conclusion') or 'failure'
        if self.job and self.job.rc not in (None, 0) and not self.run_id:
            return 'failure'
        return None

    def tick(self):
        if self.job and self.job.run_id and not self.run_id:
            self.run_id = self.job.run_id
        every = (1 if DEMO else 6) if self.outcome() is None else 60
        if self.run_id and not self.busy and time.monotonic() - self.fetched > every:
            self.busy = True
            threading.Thread(target=self._poll, daemon=True).start()
        state = self.outcome()
        if state and self.ended is None:
            self.ended = self.app.clock()
            if state == 'success':
                self.note = ''
            self.app.progress(None if state == 'success' else 'error')
            if not self.notified:
                self.notified = True
                self.app.notify('Bunni', 'The run went through!' if state == 'success' else 'The run stopped.')
        elif not state:
            self.app.progress(run_progress(self.jobs) if self.run_id else None)

    def _poll(self):
        if DEMO:
            self.run, self.jobs = demo_run(self.demo_start, self.demo_kind, self.demo_fail)
            self.fetched, self.busy = time.monotonic(), False
            self.app.wake()
            return
        try:
            self.run = gh(f'repos/{REPO}/actions/runs/{self.run_id}')
            self.jobs = gh(f'repos/{REPO}/actions/runs/{self.run_id}/jobs?per_page=50').get('jobs', [])
            self.note = ''
        except Exception as e:  # noqa: BLE001
            self.note = f'GitHub did not answer ({e}); trying again.'
        self.fetched = time.monotonic()
        self.busy = False
        self.app.wake()

    def mood(self):
        state = self.outcome()
        return 'proud' if state == 'success' else 'sad' if state else 'busy'

    def draw(self, g, t):
        x, y, w = self.frame(g, t, self.title, self.mood())
        state = self.outcome()
        if self.run_id:
            url = f'https://github.com/{REPO}/actions/runs/{self.run_id}'
            g.put(y, x + 2, 'Run ', DIM)
            g.link(y, x + 6, url, url.replace('https://', ''), LIGHT)
        elif self.job:
            g.put(y, x + 2, f'{spinner(t)} starting: checking the branch, the push check and the plan…', LIGHT)
        frac = 1.0 if state == 'success' else run_progress(self.jobs)
        bar(g, y + 3, x + 2, w - 12, frac, t, error=bool(state and state != 'success'))
        g.put(y + 3, x + w - 8, f'{int(frac*100):3d}%', TEXT, None, True)
        by = {j.get('name'): j for j in self.jobs}
        col_w = (w - 4)//2
        for i, (name, label, _) in enumerate(JOBS):
            yy = y + 5 + i % 6
            xx = x + 2 + (i//6)*col_w
            j = by.get(name)
            icon, color, info = '·', FAINT, ''
            if j:
                st, co = j.get('status'), j.get('conclusion')
                if st == 'completed':
                    if co == 'success':
                        icon, color = '✓', MINT
                        info = duration(j)
                    elif co == 'skipped':
                        icon, color, info = '–', FAINT, 'not needed'
                    elif co == 'cancelled':
                        icon, color, info = '✗', PEACH, 'cancelled'
                    else:
                        icon, color, info = '✗', RED, co or 'failed'
                elif st == 'in_progress':
                    icon, color = spinner(t), PINK
                    step = next((s.get('name') for s in j.get('steps') or [] if s.get('status') == 'in_progress'), '')
                    info = step or 'working'
                else:
                    icon, color = '◌', LAVENDER
                    waited = since(j.get('created_at'))
                    info = 'waiting for a GitHub Mac…' if waited > 90 else 'queued'
            g.put(yy, xx, icon, color, None, True)
            g.put(yy, xx + 2, label, TEXT if j else FAINT, None, bool(j and j.get('status') == 'in_progress'))
            g.put(yy, xx + 20, clip(info, col_w - 22), DIM if color != RED else RED)
        logy = y + 12
        if state == 'success':
            practice = bool(self.job and self.job.args[0] == 'try')
            prepared = bool(self.job and '--prepare' in self.job.args)
            text = ('✦ Practice run passed! Nothing was published. ✦' if practice else
                    '✦ Ready! It waits for you to let it out. ✦' if prepared else
                    "✦ It's out! Players are offered it now. ✦" if self.job else '✦ The run went through. ✦')
            g.paint(logy, x + (w - len(text))//2, text, lambda i: along(GRADIENT, i/len(text) - t*0.5), None, True)
            logy += 2
        tail = (self.job.lines if self.job else [])[-max(1, g.h - logy - 3):]
        for i, line in enumerate(tail):
            g.put(logy + i, x + 2, clip(line, w - 4), FAINT)
        if self.note:
            g.put(g.h - 3, x + 2, clip(self.note, w - 4), PEACH)
        hints = [('o', 'open on GitHub'), ('esc', 'back')]
        if state and state != 'success':
            g.put(g.h - 3, x + 2, clip(self.why(), w - 4), PEACH, None, True)
            if self.reruns():
                hints.insert(0, ('r', 're-run the parts that stopped'))
        if state == 'success':
            party(g, t - (t if self.ended is None else self.ended), t)
        self.footer(g, hints)

    def why(self):
        cancelled = [j for j in self.jobs if j.get('conclusion') == 'cancelled']
        failed = [j for j in self.jobs if j.get('conclusion') == 'failure']
        if failed:
            return f'{failed[0].get("name")} failed. Open it on GitHub to see why; nothing was published.'
        if cancelled:
            return 'GitHub stopped it, usually because it had no free Mac. Re-running usually works.'
        if self.job and self.job.lines:
            return self.job.lines[-1]
        return 'It did not go through.'

    def reruns(self):
        return any(j.get('conclusion') in ('cancelled', 'failure') for j in self.jobs)

    def key(self, k):
        if k in ('esc', 'q'):
            if self.job:
                self.job.stop()
            self.app.progress(None)
            self.app.store.refresh()
            self.app.pop()
        elif k == 'o' and self.run_id and not DEMO:
            subprocess.run(['open', f'https://github.com/{REPO}/actions/runs/{self.run_id}'], capture_output=True)
        elif k == 'r' and self.outcome() not in (None, 'success') and self.reruns() and DEMO:
            self.demo_start, self.demo_fail = time.time(), False
            self.run, self.jobs, self.ended, self.notified, self.fetched = None, [], None, False, 0.0
            self.note = 'Re-running the parts that stopped… (demo)'
        elif k == 'r' and self.outcome() not in (None, 'success') and self.reruns():
            path = f'repos/{REPO}/actions/runs/{self.run_id}/rerun-failed-jobs'
            out = subprocess.run(['gh', 'api', '-X', 'POST', path], capture_output=True, text=True)
            if out.returncode == 0:
                self.run, self.jobs, self.ended, self.notified, self.fetched = None, [], None, False, 0.0
                self.note = 'Re-running the parts that stopped…'
            else:
                self.note = (out.stderr or out.stdout).strip()[:200] or 'GitHub said no.'


def since(stamp):
    try:
        return time.time() - (time.mktime(time.strptime(stamp[:19], '%Y-%m-%dT%H:%M:%S')) - time.timezone)
    except (TypeError, ValueError):
        return 0


def duration(j):
    try:
        a = time.mktime(time.strptime(j['started_at'][:19], '%Y-%m-%dT%H:%M:%S'))
        b = time.mktime(time.strptime(j['completed_at'][:19], '%Y-%m-%dT%H:%M:%S'))
    except (KeyError, TypeError, ValueError):
        return 'done'
    s = int(b - a)
    return f'{s//60}m {s % 60:02d}s' if s >= 60 else f'{s}s'


_CONFETTI = None


def party(g, age, t):
    """Confetti for four seconds, then a few sparkles that stay; a bunny hops along the bottom."""
    global _CONFETTI
    if _CONFETTI is None or _CONFETTI[0] != (g.w, g.h):
        rnd = random.Random(7)
        _CONFETTI = ((g.w, g.h), [(rnd.random()*g.w, rnd.random()*-g.h, 4 + rnd.random()*8, rnd.random()*6.28,
                                   rnd.choice('✦✧⋆*+°·'), rnd.choice([PINK, LIGHT, LAVENDER, PEACH, MINT, BLUSH]))
                                  for _ in range(70)])
    if age < 5:
        for x0, y0, speed, phase, ch, color in _CONFETTI[1]:
            yy = int(y0 + age*speed*2.2)
            xx = int(x0 + math.sin(age*3 + phase)*2)
            if 0 <= yy < g.h - 1:
                g.put(yy, xx, ch, color, None, True)
    hop_x = int((age*14) % (g.w + 10)) - 5
    hop_y = g.h - 3 - (1 if int(age*5) % 2 else 0)
    if age < 6:
        g.put(hop_y - 1, hop_x, '(\\_/)', BLUSH)
        g.put(hop_y + 1, hop_x, '(^.^)', BLUSH)


class Output(Screen):
    """A short fork_ship.sh command (status, note, issue, promote, pull): a spinner, then what it said."""

    def __init__(self, app, title, args, answer, celebrate=True):
        super().__init__(app)
        self.title, self.celebrate = title, celebrate
        self.job = Job(args, answer, app.wake)
        self.scroll = 0
        self.ended = None

    def tick(self):
        if self.job.rc is not None and self.ended is None:
            self.ended = time.monotonic()
            self.app.store.refresh()

    def draw(self, g, t):
        mood = 'busy' if self.job.rc is None else ('proud' if self.job.rc == 0 else 'sad')
        x, y, w = self.frame(g, t, self.title, mood)
        room = max(3, g.h - y - 4)
        box(g, y, x, w, room + 2, t, 'GitHub says' if self.job.rc is not None else 'Working')
        if self.job.rc is None:
            g.put(y + 1, x + 3, f'{spinner(t)} one moment…', LIGHT, CARD)
        lines = self.job.lines[self.scroll:self.scroll + room - (1 if self.job.rc is None else 0)]
        for i, line in enumerate(lines):
            yy = y + 1 + i + (1 if self.job.rc is None else 0)
            low = line.lower()
            color = (RED if any(w_ in low for w_ in ('fail', 'error', 'cannot', 'refus')) else
                     MINT if any(w_ in low for w_ in (' ok', 'pass', 'live', 'changed', 'pulled')) else TEXT)
            if line.startswith(('#', '==', 'Version', 'Live', 'Prepared')):
                color = LIGHT
            g.put(yy, x + 3, clip(line, w - 6), color, CARD)
        if self.job.rc is not None:
            ok = self.job.rc == 0
            g.put(y + room + 2, x + 2, '✓ Done.' if ok else '✗ That did not work; the lines above say why.',
                  MINT if ok else RED, None, True)
            if ok and self.celebrate and self.ended:
                age = time.monotonic() - self.ended
                if age < 3:
                    for n in range(14):
                        g.put(y + 1 + (n*5) % room, x + 4 + (n*17 + int(age*10)) % (w - 8), '✦✧⋆'[n % 3],
                              along(GRADIENT, n/14 + age), CARD)
        self.footer(g, [('↑↓', 'scroll'), ('esc', 'back')])

    def key(self, k):
        if k in ('esc', 'q', 'enter') and self.job.rc is not None:
            self.app.pop()
        elif k == 'esc':
            self.job.stop()
            self.app.pop()
        elif k in ('up', 'k'):
            self.scroll = max(0, self.scroll - 1)
        elif k in ('down', 'j'):
            self.scroll = min(max(0, len(self.job.lines) - 3), self.scroll + 1)
        elif k == 'pgdn':
            self.scroll = min(max(0, len(self.job.lines) - 3), self.scroll + 10)
        elif k == 'pgup':
            self.scroll = max(0, self.scroll - 10)


class Confirm(Screen):
    def __init__(self, app, title, word, explain, args, answer):
        super().__init__(app)
        self.title, self.word, self.explain, self.args, self.answer = title, word, explain, args, answer
        self.typed = ''

    def draw(self, g, t):
        x, y, w = self.frame(g, t, self.title)
        box(g, y, x, w, 4, t, 'Careful')
        words, line, yy = self.explain.split(), '', y + 1
        for word in words:
            if len(line) + len(word) + 1 > w - 6:
                g.put(yy, x + 3, line, TEXT, CARD)
                yy, line = yy + 1, ''
            line = (line + ' ' + word).strip()
        g.put(yy, x + 3, line, TEXT, CARD)
        g.put(y + 5, x + 2, 'Type ', TEXT)
        g.put(y + 5, x + 7, self.word, PINK, None, True)
        g.put(y + 5, x + 8 + len(self.word), 'and press enter:', TEXT)
        col = x + 25 + len(self.word)
        g.put(y + 5, col, self.typed, BLUSH, SOFT, True)
        if int(t*2) % 2 == 0:
            g.put(y + 5, col + len(self.typed), '▏', PINK)
        self.footer(g, [('enter', 'do it'), ('esc', 'never mind')])

    def key(self, k):
        if k == 'esc':
            self.app.pop()
        elif k == 'backspace':
            self.typed = self.typed[:-1]
        elif k.startswith('text:'):
            self.typed = (self.typed + k[5:])[:12]
        elif k == 'enter' and self.typed.strip() == self.word:
            self.app.replace(Output(self.app, self.title, self.args, self.answer))


class Choose(Screen):
    def __init__(self, app, title, choices, done):
        super().__init__(app)
        self.title, self.choices, self.done = title, choices, done
        self.pick = 0

    def draw(self, g, t):
        x, y, w = self.frame(g, t, self.title)
        for i, (_, label) in enumerate(self.choices):
            sel = i == self.pick
            if sel:
                g.fill(y + i, x, w, 1, SOFT)
            g.put(y + i, x + 2, '❯' if sel else ' ', PINK, SOFT if sel else None, True)
            g.put(y + i, x + 4, clip(label, w - 6), TEXT if sel else DIM, SOFT if sel else None, sel)
        self.footer(g, [('↑↓', 'move'), ('enter', 'choose'), ('esc', 'back')])

    def key(self, k):
        if k in ('up', 'k'):
            self.pick = (self.pick - 1) % len(self.choices)
        elif k in ('down', 'j', 'tab'):
            self.pick = (self.pick + 1) % len(self.choices)
        elif k == 'esc':
            self.app.pop()
        elif k == 'enter':
            self.app.pop()
            self.done(self.choices[self.pick][0])


class Message(Screen):
    def __init__(self, app, title, text):
        super().__init__(app)
        self.title, self.text = title, text

    def draw(self, g, t):
        x, y, w = self.frame(g, t, self.title, 'sleep')
        g.put(y, x + 2, clip(self.text, w - 4), TEXT)
        self.footer(g, [('enter', 'ok')])

    def key(self, k):
        if k in ('enter', 'esc', 'q'):
            self.app.pop()


def wipe(g, age, length=0.28):
    """A new screen slides in from the left below the header, behind a glowing gradient edge."""
    if age >= length or CALM:
        return
    edge = int(g.w*age/length)
    for y in range(7, g.h - 1):
        for x in range(max(0, edge), g.w):
            g.cells[y][x] = (' ', TEXT, g.under(y), False)
        if 0 <= edge < g.w:
            g.put(y, edge, '▌', along(GRADIENT, y/g.h + age))
        if 0 <= edge - 1 < g.w:
            ch, fg, bg, bold = g.cells[y][edge - 1]
            g.cells[y][edge - 1] = (ch, fg, mix(bg, PINK, 0.35), bold)


# ── keys ─────────────────────────────────────────────────────────────────────────────────────────────────────────
SEQUENCES = {
    '\x1b[A': 'up', '\x1b[B': 'down', '\x1b[C': 'right', '\x1b[D': 'left', '\x1bOA': 'up', '\x1bOB': 'down',
    '\x1bOC': 'right', '\x1bOD': 'left', '\x1b[5~': 'pgup', '\x1b[6~': 'pgdn', '\x1b[H': 'home', '\x1b[F': 'end',
    '\x1b[I': 'focus-in', '\x1b[O': 'focus-out', '\x1b[Z': 'tab',
}


def parse_keys(data):
    """Raw terminal input to a list of key names; typed text comes as 'text:<chars>'. Bracketed paste is text."""
    out, i = [], 0
    while i < len(data):
        if data.startswith('\x1b[200~', i):
            end = data.find('\x1b[201~', i)
            end = len(data) if end < 0 else end
            out.append('text:' + data[i + 6:end].replace('\r', ' ').replace('\n', ' '))
            i = end + 6
            continue
        ch = data[i]
        if ch == '\x1b':
            for seq, name in SEQUENCES.items():
                if data.startswith(seq, i):
                    out.append(name)
                    i += len(seq)
                    break
            else:
                m = re.match(r'\x1b\[[0-9;?]*[ -/]*[@-~]', data[i:])
                if m:  # an unknown sequence: ignore it whole
                    i += len(m.group(0))
                else:
                    out.append('esc')
                    i += 1
            continue
        if ch in '\r\n':
            out.append('enter')
        elif ch in '\x7f\x08':
            out.append('backspace')
        elif ch == '\t':
            out.append('tab')
        elif ch == '\x03':
            out.append('ctrl-c')
        elif ch == '\x15':
            out.append('ctrl-u')
        elif ch >= ' ':
            out.append('text:' + ch)
        i += 1
    return out


def as_command(k):
    """'text:q' is also the command q on screens that take no text."""
    return k[5:] if k.startswith('text:') and len(k) == 6 else k


# ── the app ──────────────────────────────────────────────────────────────────────────────────────────────────────
class App:
    def __init__(self):
        self.stack = []
        self.running = True
        self.focused = True
        self.frozen_at = 0.0
        self.offset = 0.0
        self.start = time.monotonic()
        self.prev = []
        self.size = (0, 0)
        self.pipe_r, self.pipe_w = os.pipe()
        os.set_blocking(self.pipe_w, False)
        self.store = Store(self.wake)
        self.last_progress = 'unset'
        self.changed = -9.0

    # Screen stack.
    def push(self, s):
        self.stack.append(s)
        self.changed = self.clock()

    def pop(self):
        if len(self.stack) > 1:
            self.stack.pop()
            self.changed = self.clock()

    def replace(self, s):
        self.stack[-1] = s
        self.changed = self.clock()

    def quit(self):
        self.running = False

    def wake(self):
        try:
            os.write(self.pipe_w, b'.')
        except OSError:
            pass

    # Ghostty extras (other terminals ignore them).
    def progress(self, value):
        if value == self.last_progress or not sys.stdout.isatty():
            return
        self.last_progress = value
        if value is None:
            sys.stdout.write('\x1b]9;4;0;0\x07')
        elif value == 'error':
            sys.stdout.write('\x1b]9;4;2;100\x07')
        else:
            sys.stdout.write(f'\x1b]9;4;1;{int(value*100)}\x07')
        sys.stdout.flush()

    def notify(self, title, body):
        if not sys.stdout.isatty():
            return
        if GHOSTTY:
            sys.stdout.write(f'\x1b]777;notify;{title};{body}\x07')
        sys.stdout.write('\x07' if not self.focused else '')
        sys.stdout.flush()

    def clock(self):
        if not self.focused or CALM:
            return self.frozen_at
        return time.monotonic() - self.start - self.offset

    def draw(self):
        w, h = shutil.get_terminal_size((100, 30))
        if (w, h) != self.size:
            self.size = (w, h)
            self.prev = []
            sys.stdout.write('\x1b[2J')
        g = Grid(w, h)
        if w < 62 or h < 22:
            g.put(h//2, max(0, (w - 34)//2), 'Make the window a little bigger ♡', LIGHT, None, True)
        else:
            now = self.clock()
            self.stack[-1].draw(g, now)
            wipe(g, now - self.changed)
        rows = [g.row(y) for y in range(h)]
        out = ['\x1b[?2026h']
        for y, row in enumerate(rows):
            if y >= len(self.prev) or self.prev[y] != row:
                out.append(f'\x1b[{y + 1};1H{row}')
        out.append('\x1b[0m\x1b[?2026l')
        self.prev = rows
        sys.stdout.write(''.join(out))
        sys.stdout.flush()

    def handle(self, k):
        if k == 'focus-in':
            if not self.focused:
                self.offset += (time.monotonic() - self.start - self.offset) - self.frozen_at
            self.focused = True
            return
        if k == 'focus-out':
            self.frozen_at = self.clock()
            self.focused = False
            return
        if k == 'ctrl-c':
            self.quit()
            return
        screen = self.stack[-1]
        if isinstance(screen, (Ask, Confirm)) or (isinstance(screen, Review) and not screen.practice):
            screen.key(k)
        else:
            screen.key(as_command(k))

    def loop(self):
        import termios
        import tty
        fd = sys.stdin.fileno()
        saved = termios.tcgetattr(fd)
        signal.signal(signal.SIGWINCH, lambda *_: self.wake())
        signal.signal(signal.SIGTERM, lambda *_: self.quit())
        try:
            tty.setraw(fd)
            # Alternate screen, hidden cursor, focus reports, bracketed paste.
            sys.stdout.write('\x1b[?1049h\x1b[?25l\x1b[?1004h\x1b[?2004h\x1b]0;Bunni\x07')
            sys.stdout.flush()
            self.push(Menu(self))
            self.store.refresh()
            last_refresh = time.monotonic()
            while self.running:
                for screen in list(self.stack):
                    screen.tick()
                self.draw()
                animating = self.focused and not CALM
                timeout = 1/FPS if animating else 30
                ready, _, _ = select.select([fd, self.pipe_r], [], [], timeout)
                if self.pipe_r in ready:
                    try:
                        os.read(self.pipe_r, 4096)
                    except OSError:
                        pass
                if fd in ready:
                    data = os.read(fd, 4096).decode('utf-8', 'replace')
                    for k in parse_keys(data):
                        self.handle(k)
                        if not self.running:
                            break
                if isinstance(self.stack[-1], Menu) and self.focused and time.monotonic() - last_refresh > 60:
                    last_refresh = time.monotonic()
                    self.store.refresh()
        finally:
            for screen in self.stack:
                job = getattr(screen, 'job', None)
                if isinstance(job, Job) and isinstance(screen, (Output, Review)):
                    job.stop()
            sys.stdout.write('\x1b]9;4;0;0\x07\x1b[0m\x1b[?2004l\x1b[?1004l\x1b[?25h\x1b[?1049l')
            sys.stdout.flush()
            termios.tcsetattr(fd, termios.TCSADRAIN, saved)
        print('\x1b[38;2;255;143;184m(\\ /)\x1b[0m  bye! ♡' if TRUECOLOR and not NO_COLOR else '(\\ /)  bye!')


def main():
    if sys.argv[1:2] == ['--fake-ship']:
        return fake_ship(sys.argv[2:])
    if not sys.stdin.isatty() or not sys.stdout.isatty():
        print('scripts/bunni.py is a menu for a terminal window. Without one, use scripts/fork_ship.sh.')
        return 2
    App().loop()
    return 0


if __name__ == '__main__':
    sys.exit(main())

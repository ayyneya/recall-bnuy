#!/usr/bin/env python3
"""Bunni's release studio: a pretty menu in front of scripts/fork_ship.sh.

    scripts/bunni.py             the menu
    scripts/bunni.py --demo      every screen with pretend commands: nothing reaches GitHub or players
    scripts/bunni.py --recall    a design for Recall's own releases, in Recall's look (demo only)

Arrow keys, Enter and Esc, or the mouse. Everything real goes through scripts/fork_ship.sh (or a read-only
`gh api` call), so its checks and confirmations still apply; the menu adds colour, a live view of the release run,
an editor for release notes, and fewer commands to remember. Standard library only: the python3 of Xcode's
command-line tools is enough.

Animations stop while the window is in the background, and with BUNNI_CALM=1. NO_COLOR is honoured. In Ghostty
(and kitty) it also uses: the app icon as a real picture, a progress bar in the tab, clickable links, a
notification and a dock bounce when a run ends, a hand pointer over things you can click, and copy to clipboard.
BUNNI_IMAGES=0 turns the picture off, --no-mouse leaves the mouse to the terminal.
"""
from __future__ import annotations

import base64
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
import tempfile
import threading
import time
from types import SimpleNamespace
import unicodedata

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = os.environ.get('FORK_REPO', 'ayyneya/recall-bnuy')
SHIP = os.environ.get('BUNNI_SHIP', str(HERE/'fork_ship.sh'))
WORKFLOW = 'fork-release.yml'
ARGS = sys.argv[1:]
RECALL = '--recall' in ARGS
DEMO = '--demo' in ARGS or RECALL  # Recall's flow is a design: it only ever pretends
MOUSE = '--no-mouse' not in ARGS
FPS = 15

ENV_TERM = os.environ.get('TERM_PROGRAM', '')
TERM = os.environ.get('TERM', '')
GHOSTTY = ENV_TERM == 'ghostty' or 'ghostty' in TERM
KITTY = 'kitty' in TERM or ENV_TERM == 'kitty'
RICH = GHOSTTY or KITTY or ENV_TERM in ('iTerm.app', 'WezTerm')  # links, styled underlines
TRUECOLOR = os.environ.get('COLORTERM', '').lower() in ('truecolor', '24bit') or RICH or ENV_TERM == 'vscode'
NO_COLOR = bool(os.environ.get('NO_COLOR'))
CALM = os.environ.get('BUNNI_CALM', '') not in ('', '0')
IMAGES = (GHOSTTY or KITTY) and os.environ.get('BUNNI_IMAGES', '') != '0'


def hexc(v):
    return ((v >> 16) & 255, (v >> 8) & 255, v & 255)


# ── themes: semantic colour slots, so a screen never names a raw colour ──────────────────────────────────────────
THEMES = {
    'bunni': dict(  # Bunni's dark "Pastel" theme (app/Sources/Bunni/BunniLook.swift)
        name='Bunni', title='BUNNI', subtitle="release studio · Bunni's fork of Recall", motion='playful',
        bg=0x1B1120, bg2=0x28142E, surface=0x2A1A2F, raised=0x3A2140, line=0x5A3550, soft=0x47213A,
        text=0xFFEEF5, muted=0xB08AA0, faint=0x6A4A60, accent=0xFF5C93, accent2=0xFF8FB8, glow=0xFFC4DC,
        ok=0x7EE0B5, warn=0xFFB38A, err=0xFF6B7F, info=0xC79BFF,
        gradient=[0xFF5C93, 0xFF8FB8, 0xC79BFF, 0xFF8FB8, 0xFF5C93, 0xFFB38A, 0xFF5C93],
        icon='app/Resources/Bunni/AppIcon.png'),
    'recall': dict(  # Recall's own look: neutral greys, one orange accent, calm motion
        name='Recall', title='RECALL', subtitle='release console', motion='calm',
        bg=0x131417, bg2=0x17181C, surface=0x1C1D21, raised=0x25262B, line=0x34353B, soft=0x2C2418,
        text=0xECEAE6, muted=0x9C9CA2, faint=0x5C5D64, accent=0xFF9E1A, accent2=0xFFB84D, glow=0xFFD9A0,
        ok=0x46C37B, warn=0xFFB84D, err=0xFF5A4E, info=0x6EA8FF,
        gradient=[0xFF9E1A, 0xFFB03F, 0xFF9E1A, 0xF28A12, 0xFF9E1A],
        icon='app/Resources/Bunni/RecallIcon.png'),
}
_theme = THEMES['recall' if RECALL else 'bunni']
C = SimpleNamespace(**{k: ([hexc(c) for c in v] if k == 'gradient' else hexc(v) if isinstance(v, int) else v)
                       for k, v in _theme.items()})
PLAYFUL = C.motion == 'playful' and not CALM
WHITE = (255, 255, 255)

BOLD, ITALIC, DIM, UNDER, CURLY = 1, 2, 4, 8, 16


def mix(a, b, f):
    f = max(0.0, min(1.0, f))
    return (round(a[0] + (b[0] - a[0])*f), round(a[1] + (b[1] - a[1])*f), round(a[2] + (b[2] - a[2])*f))


def along(colors, f):
    """A colour at position f (0..1, wrapping) of a looping gradient."""
    f = f % 1.0
    n = len(colors) - 1
    i = min(int(f*n), n - 1)
    return mix(colors[i], colors[i + 1], f*n - i)


def grad(f):
    return along(C.gradient, f)


def xterm256(c):
    if max(c) - min(c) < 12:
        return 232 + min(23, max(0, (sum(c)//3 - 8)//10))

    def level(v):
        return 0 if v < 48 else 1 if v < 115 else (v - 35)//40
    return 16 + 36*level(c[0]) + 6*level(c[1]) + level(c[2])


def sgr(fg, bg, attr):
    codes = ['0']
    if attr & BOLD:
        codes.append('1')
    if attr & DIM:
        codes.append('2')
    if attr & ITALIC:
        codes.append('3')
    if attr & CURLY:
        codes.append('4:3' if RICH else '4')
    elif attr & UNDER:
        codes.append('4')
    if not NO_COLOR:
        if TRUECOLOR:
            codes.append(f'38;2;{fg[0]};{fg[1]};{fg[2]};48;2;{bg[0]};{bg[1]};{bg[2]}')
            if attr & (UNDER | CURLY) and RICH:
                codes.append(f'58:2::{fg[0]}:{fg[1]}:{fg[2]}')
        else:
            codes.append(f'38;5;{xterm256(fg)};48;5;{xterm256(bg)}')
    return '\x1b[' + ';'.join(codes) + 'm'


def cw(ch):
    """Columns a character takes: 2 for wide (CJK), 0 for combining marks."""
    if unicodedata.combining(ch):
        return 0
    return 2 if unicodedata.east_asian_width(ch) in ('W', 'F') else 1


def width(text):
    return sum(cw(ch) for ch in text)


def clip(text, n):
    """Cut to n columns, with … when cut."""
    if width(text) <= n:
        return text
    out, used = '', 0
    for ch in text:
        if used + cw(ch) > n - 1:
            break
        out += ch
        used += cw(ch)
    return out + '…'


def wrap(text, n):
    lines, line = [], ''
    for word in text.split():
        if line and width(line) + 1 + width(word) > n:
            lines.append(line)
            line = word
        else:
            line = (line + ' ' + word).strip()
    if line:
        lines.append(line)
    return lines or ['']


# ── the drawing surface: a grid of cells, written out only where it changed ──────────────────────────────────────
class Grid:
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.cells = [[(' ', C.text, self.under(y), 0) for _ in range(w)] for y in range(h)]
        self.links = []   # (y, x, columns, url)
        self.hits = []    # (y, x0, x1, token): what the mouse can point at
        self.images = []  # (id, y, x, columns, rows)

    def under(self, y):
        """The background of row y: a soft vertical gradient."""
        return mix(C.bg, C.bg2, y/max(1, self.h - 1))

    def put(self, y, x, text, fg=None, bg=None, attr=0):
        fg = fg or C.text
        if not 0 <= y < self.h:
            return x + width(text)
        row = self.cells[y]
        for ch in text:
            n = cw(ch)
            if n == 0:
                continue
            if 0 <= x < self.w and x + n <= self.w:
                if row[x][0] == '' and x > 0:  # overwriting the right half of a wide character
                    row[x - 1] = (' ',) + row[x - 1][1:]
                if x + n < self.w and row[x + n - 1][0] != '' and n == 1 and x + 1 < self.w and row[x + 1][0] == '':
                    row[x + 1] = (' ',) + row[x + 1][1:]
                back = bg if bg is not None else row[x][2]
                row[x] = (ch, fg, back, attr)
                if n == 2:
                    row[x + 1] = ('', fg, back, attr)
            x += n
        return x

    def paint(self, y, x, text, color_at, bg=None, attr=0):
        """Text with a colour per character."""
        for i, ch in enumerate(text):
            x = self.put(y, x, ch, color_at(i), bg, attr)
        return x

    def fill(self, y, x, w, h, bg):
        for yy in range(max(0, y), min(self.h, y + h)):
            for xx in range(max(0, x), min(self.w, x + w)):
                self.cells[yy][xx] = (' ', C.text, bg, 0)

    def link(self, y, x, url, text, fg=None, bg=None):
        self.links.append((y, x, width(text), url))
        return self.put(y, x, text, fg or C.accent2, bg, UNDER if RICH else 0)

    def hit(self, y, x0, x1, token):
        self.hits.append((y, x0, x1, token))

    def at(self, y, x):
        for yy, x0, x1, token in reversed(self.hits):
            if yy == y and x0 <= x < x1:
                return token
        return None

    def row(self, y):
        out, last = [], None
        opens = {x: (n, url) for yy, x, n, url in self.links if yy == y}
        close = -1
        for x, (ch, fg, bg, attr) in enumerate(self.cells[y]):
            if x == close:
                out.append('\x1b]8;;\x1b\\')
                close = -1
            if x in opens and RICH:
                n, url = opens[x]
                out.append(f'\x1b]8;;{url}\x1b\\')
                close = x + n
            if ch == '':
                continue
            key = (fg, bg, attr)
            if key != last:
                out.append(sgr(fg, bg, attr))
                last = key
            out.append(ch)
        if close >= 0:
            out.append('\x1b]8;;\x1b\\')
        return ''.join(out)


def card(g, y, x, w, h, t, title='', bg=None, accent=False, focus=False):
    """A rounded card. Playful themes get a slowly turning gradient border; focus makes it glow."""
    bg = bg or C.surface
    g.fill(y, x, w, h, bg)
    perimeter = 2*(w + h)

    def edge(i):
        if PLAYFUL:
            c = grad(i/perimeter - t*0.06)
            return mix(c, C.line, 0.15 if focus else 0.6)
        return C.accent if (focus or accent) else C.line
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
        label = f' {title} '
        if PLAYFUL:
            g.paint(y, x + 2, label, lambda i: grad(i/24 - t*0.12), bg, BOLD)
        else:
            g.put(y, x + 2, label, C.text if focus else C.muted, bg, BOLD)


def chip(g, y, x, text, color, solid=False):
    """A small rounded label: ▐text▌ in a tinted pill."""
    under = g.cells[y][min(max(0, x), g.w - 1)][2] if 0 <= y < g.h else C.bg
    back = color if solid else mix(under, color, 0.22)
    fore = C.bg if solid else color
    g.put(y, x, '▐', back, under)
    x = g.put(y, x + 1, text, fore, back, BOLD)
    g.put(y, x, '▌', back, under)
    return x + 2


def switch(g, y, x, on, t):
    """An on/off pill."""
    if on:
        g.put(y, x, '━━', mix(C.accent, C.glow, 0.3*abs(math.sin(t*2)) if PLAYFUL else 0))
        g.put(y, x + 2, '●', C.accent, None, BOLD)
    else:
        g.put(y, x, '●', C.faint, None, BOLD)
        g.put(y, x + 1, '━━', C.line)
    return x + 4


# ── pixel art: two pixels per cell with half blocks, so sprites are crisp and can blink ──────────────────────────
def sprite(g, y, x, rows, colors, drop=0):
    """Draws pixel rows (one character per pixel, '.' is see-through); drop moves it down by whole pixels."""
    pixels = ['.'*len(rows[0])]*drop + list(rows)
    if len(pixels) % 2:
        pixels.append('.'*len(rows[0]))
    for r in range(0, len(pixels), 2):
        top, bottom = pixels[r], pixels[r + 1]
        for i, (a, b) in enumerate(zip(top, bottom)):
            if a == '.' and b == '.':
                continue
            if a != '.' and b != '.':
                g.put(y + r//2, x + i, '▀' if a != b else '█', colors[a], colors[b])
            elif a != '.':
                g.put(y + r//2, x + i, '▀', colors[a])
            else:
                g.put(y + r//2, x + i, '▄', colors[b])


BUNNY = [  # 13 x 12 pixels; ears, face, cheeks, a little nose
    '..WW.....WW..',
    '.WPPW...WPPW.',
    '.WPPW...WPPW.',
    '.WPPW...WPPW.',
    '..WPWWWWWPW..',
    '.WWWWWWWWWWW.',
    'WWWWWWWWWWWWW',
    'WWEeWWWWWEeWW',
    'WWEEWWWWWEEWW',
    'WCCWWWNWWWCCW',
    '.WWWWMWMWWWW.',
    '..SSSSSSSSS..',
]
BUNNY_COLORS = {'W': (0xFF, 0xF3, 0xF8), 'S': (0xF2, 0xC6, 0xD8), 'P': (0xFF, 0x8F, 0xB8), 'E': (0x2A, 0x0F, 0x22),
                'e': (0xFF, 0xFF, 0xFF), 'C': (0xFF, 0xA8, 0xC9), 'N': (0xFF, 0x5C, 0x93), 'M': (0xC2, 0x18, 0x5B),
                'T': (0x9F, 0xD3, 0xFF)}


def bunny_rows(t, mood):
    rows = list(BUNNY)
    if PLAYFUL and (t % 6.5) < 0.6:  # the right ear flops for a moment
        rows[0], rows[1], rows[2], rows[3] = '..WW.........', '.WPPW.....WW.', '.WPPW....WPPW', '.WPPW...WPPW.'
    blink = (t % 4.1) < 0.15 or mood == 'sleep'
    if blink:
        rows[7], rows[8] = 'WWWWWWWWWWWWW', 'WWEEWWWWWEEWW'
    elif mood == 'proud':
        rows[7], rows[8] = 'WWWEWWWWWEWWW', 'WWEWEWWWEWEWW'
    elif mood == 'busy':
        rows[7], rows[8] = 'WWWEeWWWWWEeW', 'WWWEEWWWWWEEW'
    if mood == 'sad':
        rows[9], rows[10] = 'WTCWWWNWWWCCW', '.WWWWWMWWWWW.'
    return rows


def recall_mark(t, busy):
    """Recall's rewind mark (three triangles on orange), 14 x 12 pixels; while busy the triangles pulse in turn."""
    rows = []
    for r in range(12):
        line = ''
        for c in range(14):
            corner = (r in (0, 11) and c in (0, 13))
            if corner:
                line += '.'
                continue
            d = abs(r - 5.5)
            if 2 <= r <= 9:
                left = lambda right: right - 4 + (d - 0.5)*4/3  # noqa: E731
                if left(6) <= c <= 6:
                    line += 'D'
                    continue
                if left(9) <= c <= 9:
                    line += 'M'
                    continue
                if left(12) <= c <= 12:
                    line += 'L'
                    continue
            line += 'O'
        rows.append(line)
    pulse = int(t*3) % 3 if busy and not CALM else -1
    colors = {'O': C.accent, 'D': (0x2A, 0x1C, 0x0C), 'M': (0x7A, 0x52, 0x22), 'L': (0xB8, 0x80, 0x3A)}
    if pulse >= 0:
        key = 'DML'[2 - pulse]
        colors[key] = mix(colors[key], WHITE, 0.25)
    return rows, colors


# ── type: the big title and big numbers ──────────────────────────────────────────────────────────────────────────
LETTERS = {
    'B': ['████▄', '█   █', '████▄', '█   █', '████▀'],
    'U': ['█   █', '█   █', '█   █', '█   █', '▀███▀'],
    'N': ['█▄  █', '██▄ █', '█ ▀▄█', '█  ▀█', '█   █'],
    'I': ['███', ' █ ', ' █ ', ' █ ', '███'],
    'R': ['████▄', '█   █', '████▀', '█  ▀▄', '█   █'],
    'E': ['█████', '█    ', '████ ', '█    ', '█████'],
    'C': ['▄███▄', '█   ▀', '█    ', '█   ▄', '▀███▀'],
    'A': ['▄███▄', '█   █', '█████', '█   █', '█   █'],
    'L': ['█    ', '█    ', '█    ', '█    ', '█████'],
}
TITLE = [' '.join(LETTERS[ch][i] for ch in C.title) for i in range(5)]

DIGITS = {
    '0': ['█▀█', '█ █', '▀▀▀'], '1': ['▀█ ', ' █ ', '▀▀▀'], '2': ['▀▀█', '█▀▀', '▀▀▀'], '3': ['▀▀█', ' ▀█', '▀▀▀'],
    '4': ['█ █', '▀▀█', '  ▀'], '5': ['█▀▀', '▀▀█', '▀▀▀'], '6': ['█▀▀', '█▀█', '▀▀▀'], '7': ['▀▀█', '  █', '  ▀'],
    '8': ['█▀█', '█▀█', '▀▀▀'], '9': ['█▀█', '▀▀█', '▀▀▀'], '.': [' ', ' ', '▀'], '%': ['▀ █', ' █ ', '█ ▄'],
    ' ': ['  ', '  ', '  '],
}


def big(g, y, x, text, t, color=None):
    """Three-row numbers, like 1.6.7.7 or 56%."""
    for ch in text:
        glyph = DIGITS.get(ch)
        if not glyph:
            continue
        for r, line in enumerate(glyph):
            for i, part in enumerate(line):
                if part != ' ':
                    g.put(y + r, x + i, part, color or grad((x + i)/40 - t*0.05), None, BOLD)
        x += len(glyph[0]) + 1
    return x


def big_width(text):
    return sum(len(DIGITS[ch][0]) + 1 for ch in text if ch in DIGITS) - 1


SPARKS = '·⋆✧✦✧⋆'


def header(g, y, x, w, t, mood):
    """Six rows: the mascot, the title, the subtitle, stars and (in Ghostty) the real app icon."""
    if RECALL:
        rows, colors = recall_mark(t, mood == 'busy')
        sprite(g, y, x, rows, colors)
    else:
        drop = 1 if PLAYFUL and ((mood == 'proud' and int(t*4) % 2) or (mood == 'busy' and (t % 1.1) < 0.22)) else 0
        rows = bunny_rows(t, mood)
        sprite(g, y, x, rows[:12 - drop], BUNNY_COLORS, drop)
        if PLAYFUL and mood in ('happy', 'proud') and 0 <= (t % 7.5) - 5.5 < 1.6:
            age = (t % 7.5) - 5.5
            hy = y - int(age*1.4)
            if hy >= 0:
                g.put(hy, x + 13 + int(age*2), '♥', mix(C.accent, g.under(hy), max(0.0, age - 0.7)), None, BOLD)
        if mood == 'sleep' and PLAYFUL:
            for n in range(2):
                zy = y + 1 - int((t*0.8 + n*0.5) % 2)
                g.put(zy, x + 13 + n, 'z', mix(C.muted, g.under(zy), 0.3), None)
    tx = x + 17
    tw = len(TITLE[0])
    sweep = (t*0.35) % 1.6 - 0.3
    for r, line in enumerate(TITLE):
        for i, ch in enumerate(line):
            if ch == ' ':
                continue
            if PLAYFUL:
                base = grad(i/tw*0.9 - t*0.05 + r*0.02)
                color = mix(base, WHITE, max(0.0, 1 - abs(i/tw - sweep)*7)*0.7)
            else:
                color = mix(C.text, C.accent, 0.15 + r*0.04)
            g.put(y + r, tx + i, ch, color, None, BOLD)
    if PLAYFUL:
        g.paint(y + 5, tx, C.subtitle, lambda i: mix(C.muted, C.accent2, 0.5 + 0.5*math.sin(i*0.25 - t*1.5)))
    else:
        g.put(y + 5, tx, C.subtitle, C.muted)
    icon = ROOT/C.icon
    room = x + w - (tx + tw)
    right = x + w
    if IMAGES and icon.exists() and room >= 18:
        g.images.append((1, y, x + w - 12, 12, 6, icon))
        right = x + w - 14
    if PLAYFUL:
        for n in range(8):
            span = max(1, right - (tx + tw) - 3)
            sx = tx + tw + 2 + int((n*13 + 7) % span)
            sy = y + (n*5) % 6
            if sx < right and 0 <= sy < g.h and 0 <= sx < g.w and g.cells[sy][sx][0] == ' ':
                ch = SPARKS[int((t*1.3 + n*0.77) % len(SPARKS))]
                g.put(sy, sx, ch, mix(g.under(sy), grad(n/8), abs(math.sin(t*1.1 + n))))


def rule(g, y, x, w, t):
    if PLAYFUL:
        for i in range(w):  # the marching ants of Bunni's Discord card
            on = (i + int(t*8)) % 4 < 2
            c = grad(i/max(1, w) - t*0.1)
            g.put(y, x + i, '━' if on else '─', c if on else mix(c, g.under(y), 0.65))
    else:
        g.put(y, x, '─'*w, C.line)
        g.put(y, x, '━'*min(w, 6), C.accent)


SPIN = '⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏'


def spinner(t):
    return SPIN[int(t*12) % len(SPIN)]


def bar(g, y, x, w, f, t, error=False, rider=True):
    """A smooth progress bar (eighth blocks) with a moving shine; a little pixel bunny head rides its tip."""
    f = max(0.0, min(1.0, f))
    full = f*w
    for i in range(w):
        if i < int(full):
            c = C.err if error else (grad(i/w*0.6 - t*0.2) if PLAYFUL else C.accent)
            if PLAYFUL:
                c = mix(c, WHITE, max(0.0, 1 - abs(i - ((t*18) % (w + 20) - 10))/5)*0.45)
            g.put(y, x + i, '█', c)
        elif i == int(full) and full < w:
            g.put(y, x + i, '▏▎▍▌▋▊▉'[min(6, int((full - int(full))*7))], C.err if error else C.accent2)
        else:
            g.put(y, x + i, '─', C.line)
    if rider and PLAYFUL and not error:
        tip = x + min(w - 1, int(full))
        sprite(g, y - 1 - (1 if int(t*3) % 2 and f < 1 else 0), tip - 1, ['W..W', 'WWWW'], BUNNY_COLORS)


# ── GitHub, git and fork_ship.sh ─────────────────────────────────────────────────────────────────────────────────
def gh(path):
    out = subprocess.run(['gh', 'api', path], capture_output=True, text=True, timeout=40)
    if out.returncode:
        said = (out.stderr or out.stdout).strip().splitlines()
        raise RuntimeError(said[-1] if said else 'gh failed')
    return json.loads(out.stdout)


def players_version(tag):
    m = re.fullmatch(r'v?(\d+\.\d+\.\d+)-bunni(?:\.(\d+))?(?:-dry\.\d+)?', tag or '')
    if not m:
        return (tag or '?').lstrip('v')
    return m.group(1) + ('.' + m.group(2) if m.group(2) else '')


def seconds_ago(stamp):
    try:
        return time.time() - (time.mktime(time.strptime(stamp[:19], '%Y-%m-%dT%H:%M:%S')) - time.timezone)
    except (TypeError, ValueError):
        return 0.0


def ago(stamp):
    s = max(0, seconds_ago(stamp))
    for size, name in ((86400, 'day'), (3600, 'hour'), (60, 'minute')):
        if s >= size:
            n = int(s//size)
            return f'{n} {name}{"s" if n != 1 else ""} ago'
    return 'just now'


def stamp(seconds_back):
    return time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(time.time() - seconds_back))


def took(j):
    try:
        s = int(seconds_ago(j['started_at']) - seconds_ago(j['completed_at']))
    except (KeyError, TypeError):
        return ''
    return f'{s//60}m {s % 60:02d}s' if s >= 60 else f'{s}s'


def git(*args):
    out = subprocess.run(['git', '-C', str(ROOT), *args], capture_output=True, text=True)
    return out.stdout.strip() if out.returncode == 0 else ''


def notes_module():
    sys.path.insert(0, str(HERE))
    try:
        import fork_notes
        return fork_notes
    except Exception:  # noqa: BLE001 - the editor falls back to a plain list
        return None
    finally:
        sys.path.pop(0)


def parse_notes(body):
    """English, Chinese and Korean lines plus the known-issue line of a release page."""
    module = notes_module()
    if module:
        page = module.parse(body or '')
        issue = page.get('known_issue') or {}
        return {'en': list(page['note'].get('en') or []), 'zh': list(page['note'].get('zh') or []),
                'ko': list(page['note'].get('ko') or []), 'issue': issue.get('en') or '', 'legacy': page['legacy']}
    lines = re.findall(r'^- (.+)$', (body or '').split('## From Recall')[0], flags=re.M)
    return {'en': lines, 'zh': [], 'ko': [], 'issue': '', 'legacy': True}


BUNNI_JOBS = [  # name in the workflow, what it is called here, rough share of a run's time
    ('plan', 'Plan', 1), ('merge', 'Merge Recall', 3), ('repair', 'Repair by Claude', 6), ('guard', 'Safety check', 1),
    ('build', 'Build', 12), ('claim', 'Claim the version', 1), ('sign', 'Sign', 4), ('smoke', 'Launch test', 3),
    ('patches', 'Small updates', 7), ('verify', 'Verify', 3), ('release', 'Publish', 2), ('report', 'Report', 1),
]
RECALL_JOBS = [  # a design for Recall: the steps Asher's own release script takes, plus patches
    ('build', 'Build the app', 10), ('runtime', 'Pack the runtime', 6), ('sign', 'Sign', 3),
    ('notarize', 'Notarize with Apple', 12), ('staple', 'Staple', 2), ('dmg', 'Disk image', 4),
    ('patches', 'Small updates', 6), ('verify', 'Verify', 3), ('upload', 'Upload to GitHub', 3),
]
JOBS = RECALL_JOBS if RECALL else BUNNI_JOBS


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


def current_step(jobs):
    for j in jobs:
        if j.get('status') == 'in_progress':
            step = next((s.get('name') for s in j.get('steps') or [] if s.get('status') == 'in_progress'), '')
            return j.get('name'), step
    return None, ''


class Store:
    """Live facts for the home screen, fetched in the background."""

    def __init__(self, wake):
        self.wake = wake
        self.lock = threading.Lock()
        self.live, self.prepared, self.pulled, self.active, self.jobs = None, [], [], None, []
        self.error, self.loaded, self.branch, self.busy = '', False, '', False

    def refresh(self):
        if not self.busy:
            self.busy = True
            threading.Thread(target=self._fetch, daemon=True).start()

    def _fetch(self):
        live, prepared, pulled, active, jobs, error = None, [], [], None, [], ''
        try:
            if DEMO:
                time.sleep(0.7)
                live, prepared, pulled = demo_releases()
            else:
                for r in gh(f'repos/{REPO}/releases?per_page=30'):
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
                active = next((r for r in runs if r.get('status') in ('queued', 'in_progress', 'waiting', 'pending')),
                              None)
                if active:
                    jobs = gh(f'repos/{REPO}/actions/runs/{active["id"]}/jobs?per_page=50').get('jobs', [])
        except FileNotFoundError:
            error = 'gh is not installed (brew install gh), so I cannot see GitHub.'
        except Exception as e:  # noqa: BLE001 - shown on the card, never fatal
            error = str(e) or 'GitHub did not answer.'
        branch = 'demo' if DEMO else git('rev-parse', '--abbrev-ref', 'HEAD')
        dirty = (not DEMO) and bool(git('status', '--porcelain'))
        with self.lock:
            self.live, self.prepared, self.pulled, self.active, self.jobs = live, prepared, pulled, active, jobs
            self.error, self.loaded = error, True
            self.branch = branch + (' · uncommitted changes' if dirty else '') if branch else ''
            self.busy = False
        self.wake()


class Job:
    """fork_ship.sh commands run one after another in the background; their output collected line by line."""

    def __init__(self, commands, answer, wake):
        if commands and isinstance(commands[0], str):
            commands = [commands]
        self.commands, self.answer, self.wake = commands, answer, wake
        self.args = commands[0] if commands else []
        self.lines, self.rc, self.run_id, self.proc = [], None, None, None
        self.tmp = tempfile.mkdtemp(prefix='bunni-')
        self.started = time.monotonic()
        threading.Thread(target=self._go, daemon=True).start()

    def plan(self):
        """The plan fork_ship.sh wrote for `plan`, if it did."""
        try:
            return json.loads((Path(self.tmp)/'fork-ship-plan.json').read_text())
        except (OSError, ValueError):
            return None

    def _go(self):
        env = dict(os.environ, GH_PAGER='', PAGER='cat', NO_COLOR='1', GH_NO_UPDATE_NOTIFIER='1', TMPDIR=self.tmp)
        for args in self.commands:
            me = str(Path(__file__).resolve())
            pretend = [sys.executable, me, '--fake-ship'] + (['--recall'] if RECALL else [])
            command = [*pretend, *args] if DEMO else [SHIP, *args]
            try:
                self.proc = subprocess.Popen(command, cwd=str(ROOT), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                             stderr=subprocess.STDOUT, text=True, env=env, start_new_session=True)
            except OSError as e:
                self.lines.append(f'Could not start {command[0]}: {e}')
                self.rc = 127
                self.wake()
                return
            try:
                self.proc.stdin.write(self.answer)
                self.proc.stdin.close()
            except OSError:
                pass
            for line in self.proc.stdout:
                line = re.sub(r'\x1b\[[0-9;?]*[A-Za-z]', '', line.rstrip('\n'))
                if '\r' in line:  # redrawn in place: keep what it ended as
                    line = line.split('\r')[-1]
                self.lines.append(line)
                m = re.search(r'/actions/runs/(\d+)', line)
                if m:
                    self.run_id = m.group(1)
                self.wake()
            rc = self.proc.wait()
            if rc:
                self.rc = rc
                self.wake()
                return
        self.rc = 0
        self.wake()

    def stop(self):
        if self.proc and self.rc is None:
            try:
                os.killpg(self.proc.pid, signal.SIGTERM)
            except OSError:
                pass


# ── demo: a pretend GitHub and a pretend fork_ship.sh ───────────────────────────────────────────────────────────
def demo_releases():
    fixture = ROOT/'tests/fixtures/fork/releases-2026-11-30.json'
    try:
        body = json.loads(fixture.read_text())[0]['body']
    except (OSError, ValueError, KeyError, IndexError):
        body = "## What's new\n\n- Discord card update\n- Fixed wrong numbers on the card\n\n## From Recall 1.6.7\n"
    asset = {'download_count': 42}
    live = {'tag_name': 'v1.6.7-bunni.6', 'name': 'Recall (Bunni) 1.6.7.6', 'published_at': stamp(26*3600),
            'html_url': f'https://github.com/{REPO}/releases', 'assets': [asset, asset], 'body': body}
    prepared = [{'tag_name': 'v1.6.7-bunni.7', 'name': 'Recall (Bunni) 1.6.7.7', 'prerelease': True,
                 'created_at': stamp(3*3600), 'body': body.replace('Discord card update', 'Themes you can share')}]
    if RECALL:
        live = dict(live, tag_name='v1.6.7', name='Recall 1.6.7', html_url='https://github.com/AsherJN/recall/releases')
        prepared = []
    return live, prepared, []


DEMO_TIMES = {'plan': 3, 'merge': 5, 'repair': 0, 'guard': 2, 'build': 12, 'claim': 1, 'sign': 5, 'smoke': 4,
              'patches': 7, 'verify': 4, 'release': 3, 'report': 2, 'runtime': 5, 'notarize': 9, 'staple': 2,
              'dmg': 4, 'upload': 3}
DEMO_STEPS = {'build': ['Check out', 'Install the tools', 'Build the app', 'Strip and pack'],
              'sign': ['Unlock the certificate', 'Sign the app', 'Check the leaf pin', 'Checksum the image'],
              'patches': ['Fetch the bases', 'Make the small updates', 'Legacy update test'],
              'verify': ['Compare trees', 'Kind contract', 'The doctor'],
              'notarize': ['Upload to Apple', 'Wait for Apple', 'Read the log']}


def demo_run(start, kind, fail):
    """A run as GitHub would describe it, `now - start` seconds in. Mac jobs first wait for a runner."""
    elapsed = time.time() - start
    clock, jobs, status, conclusion = 0.0, [], 'in_progress', None
    for name, _, _ in JOBS:
        length = DEMO_TIMES.get(name, 3)
        skipped = (name == 'repair') or (name == 'merge' and kind != 'recall') or \
                  (name == 'claim' and kind == 'try')
        wait = 4 if name == 'sign' and not RECALL else 0
        job = {'name': name, 'created_at': stamp(elapsed - clock + (120 if wait else 0)), 'steps': []}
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
        if fail and name == ('notarize' if RECALL else 'sign'):
            job.update(status='completed', conclusion='failure' if RECALL else 'cancelled',
                       started_at=stamp(elapsed - begin), completed_at=stamp(elapsed - begin))
            jobs.append(job)
            status, conclusion = 'completed', 'failure'
            break
        if elapsed < begin + length:
            names = DEMO_STEPS.get(name, ['Working'])
            k = int((elapsed - begin)/length*len(names))
            steps = [{'name': n, 'status': 'completed' if i < k else 'in_progress' if i == k else 'queued'}
                     for i, n in enumerate(names)]
            job.update(status='in_progress', steps=steps, started_at=stamp(elapsed - begin))
            jobs.append(job)
            break
        job.update(status='completed', conclusion='success', started_at=stamp(elapsed - begin),
                   completed_at=stamp(elapsed - begin - length))
        jobs.append(job)
        clock = begin + length
    else:
        status, conclusion = 'completed', 'success'
    return {'status': status, 'conclusion': conclusion, 'created_at': stamp(elapsed)}, jobs


def fake_ship(args):
    """What fork_ship.sh would print, without touching git or GitHub. `plan` also writes its plan file."""
    verb = args[0] if args else ''
    say = print
    if verb == 'plan':
        time.sleep(1.0)
        kind = args[1] if len(args) > 1 else 'small'
        words = [a for a in args[2:] if not a.startswith('--')]
        plan = {'run': True, 'real_version': '1.6.8' if RECALL else '1.6.7-bunni.7', 'kind': kind,
                'urgent': '--urgent' in args, 'dry_run': False, 'prepare': '--prepare' in args, 'at': None,
                'base': '1.6.7', 'reference': {'version': '1.6.7-bunni.6'}, 'last_live': 'v1.6.7-bunni.6',
                'commits': ["eb30b12 Release: follow Recall's releases",
                            '4928b2f Release: publish the disk image unsigned again',
                            'a942676 Mac checks: clear quarantine on a scratch copy'],
                'bases': ['1.6.7-bunni.4', '1.6.7-bunni.5', '1.6.7-bunni.6'], 'quiet_since': '1.6.7-bunni.6',
                'note': {'en': words[:1] or ["Recall 1.6.8's changes"]}, 'heading': None, 'announce': False,
                'warnings': ['This is the demo: nothing here is real.'], 'upstream_tag': 'v1.6.8'}
        if RECALL:
            plan.update({'reference': {'version': '1.6.7'}, 'last_live': 'v1.6.7', 'bases': ['1.6.6', '1.6.7'],
                         'quiet_since': None, 'upstream_tag': None,
                         'commits': ['3f1c2a9 Demo commit: faster startup', '8b77d10 Demo commit: overlay fades',
                                     'c0ffee1 Demo commit: settings wording']})
        if 'oops' in ' '.join(words).lower():
            plan = {'run': False, 'reason': 'there are no commits since v1.6.7-bunni.6, the live release'}
        Path(os.environ.get('TMPDIR', '/tmp'), 'fork-ship-plan.json').write_text(json.dumps(plan))
        say('Next release   1.6.7-bunni.7  (demo)')
        return 0 if plan['run'] else 1
    if verb == 'status':
        time.sleep(0.8)
        for line in ('Live: v1.6.7-bunni.6 (ok)', '      84 downloads of its files', 'Prepared: v1.6.7-bunni.7', '',
                     'v1.6.7-bunni.6: minimum macOS 26.5', "  en       ['Discord card update', 'Fixed wrong numbers']",
                     "  zh-Hans  ['更新了 Discord 卡片']", "  ko       ['디스코드 카드 업데이트']",
                     '  on 1.6.7-bunni.5    -> patch 782,972 bytes; v2 copies see it as big',
                     '  on 1.6.7-bunni.4    -> patch 922,724 bytes; v2 copies see it as big',
                     '  on 1.6.7-bunni.3    -> full image 251,247,026 bytes (no patch code in this version)',
                     '  on 1.6.7-bunni      -> full image 251,247,026 bytes (no patch code in this version)',
                     '  warning: this is the demo', '  ok'):
            say(line)
        return 0
    if verb in ('fix', 'small', 'big', 'recall', 'try'):
        sys.stdin.read()
        if RECALL:
            for line in ('Checking the working tree… clean', 'Version 1.6.8 (build 168)',
                         'Building on this Mac, every step below  (demo)'):
                say(line)
                time.sleep(0.5)
            return 0
        say('Checking the branch… ok')
        time.sleep(0.5)
        say('Waiting for the push check… passed')
        time.sleep(0.5)
        say(f'Following https://github.com/{REPO}/actions/runs/0  (demo)')
        return 0
    time.sleep(0.8)
    say({'promote': 'v1.6.7-bunni.7 is live.  (demo)',
         'pull': 'Pulled v1.6.7-bunni.6. Latest is v1.6.7-bunni.5 again. 84 downloads so far.  (demo)',
         'issue': 'Changed the page of v1.6.7-bunni.6.  (demo)'}.get(
        verb, 'Changed the page of v1.6.7-bunni.6.  (demo)'))
    return 0


# ── screens ──────────────────────────────────────────────────────────────────────────────────────────────────────
class Area(SimpleNamespace):
    pass


class Screen:
    takes_text = False

    def __init__(self, app):
        self.app = app
        self.pick = 0

    def draw(self, g, t):
        raise NotImplementedError

    def key(self, k):
        pass

    def tick(self):
        pass

    def hover(self, token):
        if token and token[0] == 'pick':
            self.pick = token[1]

    def click(self, token):
        if not token:
            return
        if token[0] == 'pick':
            self.pick = token[1]
            self.key('enter')
        elif token[0] == 'key':
            self.key(token[1])

    def mood(self):
        return 'happy'

    def frame(self, g, t, title=''):
        """Header, rule and an optional title; returns the area left for the screen."""
        w = min(g.w - 4, 92)
        x = (g.w - w)//2
        roomy = g.h >= 32
        top = 1 if roomy else 0
        mood = 'sleep' if not self.app.focused else self.mood()
        header(g, top, x, w, t, mood)
        line = top + 7 if roomy else top + 6
        rule(g, line, x, w, t)
        y = line + 1
        if title:
            g.put(y, x + 1, title, C.text, None, BOLD)
            y += 2
        else:
            y += 1
        if DEMO:
            chip(g, 0, g.w - 27, 'DEMO · nothing is real', C.warn)
        return Area(x=x, y=y, w=w, bottom=g.h - 2)

    def footer(self, g, hints):
        y = g.h - 1
        g.fill(y, 0, g.w, 1, C.surface)
        x = 2
        for name, what, key in hints:
            if x + width(name) + width(what) + 5 > g.w - 10:
                break  # the rest are in the ? overlay
            start = x
            x = g.put(y, x, f' {name} ', C.bg, C.accent2 if PLAYFUL else C.muted, BOLD)
            x = g.put(y, x, f' {what}  ', C.muted, C.surface)
            g.hit(y, start, x, ('key', key))
        g.hit(y, g.w - 9, g.w, ('key', '?'))
        g.put(y, g.w - 8, ' ? help ', C.faint, C.surface)
        if not self.app.focused:
            g.put(y, g.w - 36, 'resting while in the background', C.faint, C.surface)


# Home ───────────────────────────────────────────────────────────────────────────────────────────────────────────
class Menu(Screen):
    def __init__(self, app):
        super().__init__(app)
        self.moved = 0.0

    def items(self):
        s = self.app.store
        if RECALL:
            out = [
                ('▶', 'Build a release', 'Build, sign, notarize and publish the next Recall.',
                 'python3 scripts/release.py 1.6.8', 'Players get an update', self.release),
                ('◇', 'Practice build', 'Everything except the upload, to see that it all works.',
                 'python3 scripts/release.py 1.6.8 --practice', 'Players: nothing changes', self.practice),
                ('⇣', 'Small updates', 'Make the small updates from the last releases to this build, and test '
                 'each with the update code those versions have.', 'python3 scripts/update_patch.py release ...',
                 'Players download kilobytes, not 251 MB', self.patches),
                ('◈', 'Status', 'What is live, and what each installed version would download.',
                 'gh release list', 'Read only', self.status),
                ('↩', 'Take a release back', 'Stop offering the newest release; the one before is offered again.',
                 'gh release edit ... --latest', 'Players stop being offered it', self.pull),
                ('×', 'Quit', 'See you next release.', '', '', self.app.quit),
            ]
            return out
        out = [
            ('✦', 'Release an update', 'Build, sign, test and publish a fix, a small update or a big one. '
             'You see the plan first and type release to start.', 'scripts/fork_ship.sh small "…"',
             'Players get an update', self.release),
            ('✧', 'Practice run', 'Everything a release does, except publishing. The files can be downloaded '
             'from the run for a day.', 'scripts/fork_ship.sh try small "…"', 'Players: nothing changes',
             self.practice),
            ('↻', 'Follow Recall now', "Merge Recall's latest release into Bunni and build it, instead of waiting for "
             'the hourly check.', 'scripts/fork_ship.sh recall', 'Players get an update', self.recall),
            ('✎', 'Release notes', 'Edit the lines of a published release in English, Chinese and Korean, and set '
             'or clear a heads-up line.', 'scripts/fork_ship.sh note --line "…"', 'Players see the new lines',
             self.notes),
            ('◈', 'Status & health', 'What is live, what is waiting, and what every installed version would '
             'download.', 'scripts/fork_ship.sh status', 'Read only', self.status),
            ('▲', 'Let a prepared one out', 'A prepared release goes live: players are offered it.',
             'scripts/fork_ship.sh promote', 'Players get an update', self.promote),
            ('▼', 'Take the live one back', 'Stop offering the live release; the one before it is offered again.',
             'scripts/fork_ship.sh pull', 'Players stop being offered it', self.pull),
            ('×', 'Quit', 'See you next release.', '', '', self.app.quit),
        ]
        if s.active:
            out.insert(0, ('●', 'Watch the running release', 'A release run is going on GitHub right now. Watch '
                           'every step live.', '', 'Read only', self.watch))
        return out

    def draw(self, g, t):
        a = self.frame(g, t)
        y = self.tiles(g, a, t)
        items = self.items()
        self.pick = min(self.pick, len(items) - 1)
        two = a.w >= 78
        lw = 36 if two else a.w
        room = max(1, a.bottom - y)
        first = max(0, self.pick - room + 1)
        for i, (icon, name, _, _, _, _) in enumerate(items):
            yy = y + i - first
            if yy < y or yy > a.bottom:
                continue
            sel = i == self.pick
            if sel:
                for xx in range(a.x, a.x + lw):
                    g.put(yy, xx, ' ', None, mix(C.soft, g.under(yy), max(0.0, (xx - a.x - lw*0.6)/(lw*0.4))))
                g.put(yy, a.x, '▌', grad(t*0.2) if PLAYFUL else C.accent)
                g.put(yy, a.x + 2, icon, grad(t*0.3) if PLAYFUL else C.accent, None, BOLD)
                if PLAYFUL:
                    g.paint(yy, a.x + 4, name, lambda k: grad(k/30 - t*0.3), None, BOLD)
                else:
                    g.put(yy, a.x + 4, name, C.text, None, BOLD)
            else:
                g.put(yy, a.x + 2, icon, C.faint)
                g.put(yy, a.x + 4, name, C.text if name != 'Quit' else C.muted)
            g.hit(yy, a.x, a.x + lw, ('pick', i))
        if two:
            self.detail(g, Area(x=a.x + lw + 2, y=y, w=a.w - lw - 2, bottom=a.bottom), items[self.pick], t)
        self.footer(g, [('↑↓', 'move', 'down'), ('enter', 'choose', 'enter'), ('r', 'refresh', 'r'),
                        ('q', 'quit', 'q')])

    def detail(self, g, a, item, t):
        icon, name, about, command, effect, _ = item
        h = min(a.bottom - a.y + 1, 9)
        card(g, a.y, a.x, a.w, h, t, '', C.surface)
        g.put(a.y + 1, a.x + 2, icon + ' ', C.accent, C.surface, BOLD)
        g.put(a.y + 1, a.x + 4, name, C.text, C.surface, BOLD)
        shown = int((t - self.moved)*90) if PLAYFUL else 10**6
        lines = wrap(about, a.w - 4)
        budget = shown
        for i, line in enumerate(lines[:h - 5]):
            part = line[:max(0, budget)]
            budget -= len(line)
            g.put(a.y + 2 + i, a.x + 2, part, C.muted, C.surface)
        y = a.y + h - 3
        if effect:
            chip(g, y, a.x + 2, effect, C.ok if effect.startswith('Read') or 'nothing' in effect else C.accent)
        if command:
            g.put(y + 1, a.x + 2, clip('$ ' + command, a.w - 4), C.faint, C.surface)

    def tiles(self, g, a, t):
        """Three tiles: what is live, what is waiting, what is running."""
        s = self.app.store
        roomy = a.bottom - a.y >= 18
        h = 6 if roomy else 4
        gap = 2
        tw = (a.w - 2*gap)//3
        xs = [a.x, a.x + tw + gap, a.x + 2*(tw + gap)]
        titles = ['LIVE', 'WAITING', 'RUNNING']
        with s.lock:
            for i, x in enumerate(xs):
                card(g, a.y, x, tw if i < 2 else a.w - 2*(tw + gap), h, t, titles[i], C.surface)
            if not s.loaded:
                for i, x in enumerate(xs):  # a shimmering placeholder while GitHub answers
                    for k in range(tw - 6):
                        c = mix(C.raised, C.line, 0.5 + 0.5*math.sin(k*0.3 - t*4)) if PLAYFUL else C.raised
                        g.put(a.y + 2, x + 3 + k, '▀', c, C.surface)
                return a.y + h + 1
            if s.error:
                g.put(a.y + 1, xs[0] + 2, clip('✗ ' + s.error, a.w - 4), C.err, C.surface)
                g.put(a.y + 2, xs[0] + 2, 'Check that gh is signed in: gh auth status', C.muted, C.surface)
                return a.y + h + 1
            self.tile_release(g, xs[0], a.y, tw, h, t, s.live, 'live')
            first = s.prepared[0] if s.prepared else None
            self.tile_release(g, xs[1], a.y, tw, h, t, first, 'waiting', extra=len(s.prepared) - 1)
            self.tile_run(g, xs[2], a.y, a.w - 2*(tw + gap), h, t, s)
            if s.branch:
                g.put(a.y + h - 1, a.x + a.w - width(s.branch) - 4, f' {s.branch} ', C.faint, C.surface)
        return a.y + h + 1

    def tile_release(self, g, x, y, w, h, t, release, what, extra=0):
        if not release:
            g.put(y + h//2, x + 3, 'nothing waiting' if what == 'waiting' else 'nothing live', C.faint, C.surface)
            return
        version = players_version(release.get('tag_name'))
        if h >= 6 and big_width(version) <= w - 6:
            big(g, y + 1, x + 3, version, t, None if PLAYFUL else (C.text if what == 'live' else C.accent2))
        else:
            g.put(y + 1, x + 3, version, C.accent if what == 'live' else C.accent2, C.surface, BOLD)
        if what == 'live':
            downloads = sum(a.get('download_count', 0) for a in release.get('assets', []))
            sub = f'{ago(release.get("published_at"))} · {downloads} downloads'
            g.link(y + h - 2, x + 3, release.get('html_url', ''), clip(sub, w - 6), C.muted, C.surface)
        else:
            sub = f'prepared {ago(release.get("created_at"))}' + (f' · +{extra} more' if extra > 0 else '')
            g.put(y + h - 2, x + 3, clip(sub, w - 6), C.muted, C.surface)

    def tile_run(self, g, x, y, w, h, t, s):
        if not s.active:
            g.put(y + h//2 - (1 if h >= 6 else 0), x + 3, 'all calm', C.ok, C.surface, BOLD)
            if h >= 6:
                g.put(y + h//2, x + 3, 'no release is running', C.faint, C.surface)
            return
        frac = run_progress(s.jobs)
        name, step = current_step(s.jobs)
        label = dict((n, lab) for n, lab, _ in JOBS).get(name, 'starting')
        g.put(y + 1, x + 3, spinner(t) + ' ', C.accent, C.surface, BOLD)
        g.put(y + 1, x + 5, clip(label, w - 8), C.text, C.surface, BOLD)
        if h >= 6:
            g.put(y + 2, x + 5, clip(step or 'waiting for a runner', w - 8), C.muted, C.surface)
        bar(g, y + h - 3 if h >= 6 else y + 2, x + 3, w - 12, frac, t, rider=False)
        g.put(y + h - 3 if h >= 6 else y + 2, x + w - 8, f'{int(frac*100):3d}%', C.text, C.surface, BOLD)
        if h >= 6:
            g.put(y + h - 2, x + 3, f'started {ago(s.active.get("created_at"))}', C.faint, C.surface)

    def key(self, k):
        items = self.items()
        if k in ('up', 'k', 'down', 'j', 'tab'):
            self.moved = self.app.clock()
        if k in ('up', 'k'):
            self.pick = (self.pick - 1) % len(items)
        elif k in ('down', 'j', 'tab'):
            self.pick = (self.pick + 1) % len(items)
        elif k == 'enter':
            items[self.pick][5]()
        elif k == 'r':
            self.app.store.refresh()
        elif k in ('q', 'esc'):
            self.app.quit()
        elif k.isdigit() and 1 <= int(k) <= len(items):
            self.pick = int(k) - 1
            items[self.pick][5]()

    def hover(self, token):
        if token and token[0] == 'pick' and token[1] != self.pick:
            self.pick = token[1]
            self.moved = self.app.clock()

    # The flows.
    def release(self):
        self.app.push(Kinds(self.app, practice=False))

    def practice(self):
        self.app.push(Kinds(self.app, practice=True))

    def recall(self):
        self.app.push(Review(self.app, 'recall', '', practice=False, prepare=False, urgent=False))

    def patches(self):
        self.app.push(Run(self.app, 'Small updates', ['try', 'patches'], answer=''))

    def status(self):
        self.app.push(Status(self.app))

    def watch(self):
        active = self.app.store.active
        if active:
            self.app.push(Run(self.app, 'The running release', None, run_id=str(active['id'])))

    def notes(self):
        s = self.app.store
        choices = []
        if s.live:
            choices.append((s.live, f'{players_version(s.live["tag_name"])}  live  ·  {s.live["tag_name"]}'))
        for r in s.prepared:
            choices.append((r, f'{players_version(r["tag_name"])}  prepared  ·  {r["tag_name"]}'))
        if not choices:
            self.app.push(Message(self.app, 'No release to edit', 'There is no live or prepared release yet.'))
        elif len(choices) == 1:
            self.app.push(Notes(self.app, choices[0][0]))
        else:
            self.app.push(Choose(self.app, 'Whose notes?', choices, lambda r: self.app.push(Notes(self.app, r))))

    def promote(self):
        s = self.app.store
        choices = [(r['tag_name'], f'{players_version(r["tag_name"])}  prepared {ago(r.get("created_at"))}')
                   for r in s.prepared]
        choices += [(r['tag_name'], f'{players_version(r["tag_name"])}  pulled earlier, be careful') for r in s.pulled]
        if not choices:
            self.app.push(Message(self.app, 'Nothing to let out', 'There is no prepared release right now.'))
            return
        self.app.push(Choose(self.app, 'Which one should players get?', choices,
                             lambda tag: self.app.push(Confirm(
                                 self.app, f'Let {players_version(tag)} out', 'promote',
                                 f'Players will be offered {tag}.', [['promote', tag]], 'promote\n'))))

    def pull(self):
        live = self.app.store.live
        if not live:
            self.app.push(Message(self.app, 'Nothing to take back', 'There is no live release right now.'))
            return
        tag = live['tag_name']
        self.app.push(Confirm(self.app, f'Take {players_version(tag)} back', 'pull',
                              f'{tag} stops being offered and the release before it is offered again. '
                              'Players who already updated keep it.', [['pull']], ''))


# The kind ───────────────────────────────────────────────────────────────────────────────────────────────────────
KINDS = [
    ('fix', 'Fix', 'something was broken and now works', 'quiet: a button in the footer',
     ['╭──────────╮', '│          │', '│      [↑] │', '╰──────────╯']),
    ('small', 'Small', 'a few fixes or a small improvement', 'the update prompt, once',
     ['╭──────────╮', '│ ╭──────╮ │', '│ │Update│ │', '╰─┴──────┴─╯']),
    ('big', 'Big', 'a feature worth showing', "the prompt, then What's New",
     ['╭──────────╮', '│ ✦ New! ✦ │', '│ ▀▀▀ ▀▀▀  │', '╰──────────╯']),
]


class Kinds(Screen):
    def __init__(self, app, practice):
        super().__init__(app)
        self.practice = practice
        self.kinds = list(KINDS)
        if practice:
            self.kinds.append(('recall', 'Recall', "Recall's latest, merged", 'like a big one',
                               ['╭──────────╮', '│  ◀◀◀     │', '│   + ✦    │', '╰──────────╯']))
        self.pick = 1

    def draw(self, g, t):
        a = self.frame(g, t, 'Practice run: which kind?' if self.practice else 'Which kind of update?')
        n = len(self.kinds)
        gap = 2
        cw_ = (a.w - gap*(n - 1))//n
        h = 14
        for i, (_, name, what, players, art) in enumerate(self.kinds):
            x = a.x + i*(cw_ + gap)
            sel = i == self.pick
            lift = 1 if sel and PLAYFUL else 0
            card(g, a.y - lift, x, cw_, h, t, '', C.raised if sel else C.surface, focus=sel)
            bg = C.raised if sel else C.surface
            for r, line in enumerate(art):
                g.put(a.y - lift + 1 + r, x + (cw_ - width(line))//2, line, C.accent2 if sel else C.faint, bg)
            if sel and PLAYFUL:
                g.paint(a.y - lift + 6, x + 2, name, lambda k: grad(k/8 - t*0.3), bg, BOLD)
            else:
                g.put(a.y - lift + 6, x + 2, name, C.text, bg, BOLD)
            for r, line in enumerate(wrap(what, cw_ - 4)[:2]):
                g.put(a.y - lift + 7 + r, x + 2, line, C.muted if sel else C.faint, bg)
            g.put(a.y - lift + 10, x + 2, 'players see', C.faint, bg)
            for r, line in enumerate(wrap(players, cw_ - 4)[:2]):
                g.put(a.y - lift + 11 + r, x + 2, line, C.accent2 if sel else C.faint, bg, ITALIC)
            for r in range(h):
                g.hit(a.y - lift + r, x, x + cw_, ('pick', i))
        g.put(a.y + h + 1, a.x + 1, 'Not sure? Pick Small.', C.faint)
        self.footer(g, [('←→', 'choose', 'right'), ('enter', 'next', 'enter'), ('esc', 'back', 'esc')])

    def key(self, k):
        if k in ('left', 'up', 'h', 'k'):
            self.pick = (self.pick - 1) % len(self.kinds)
        elif k in ('right', 'down', 'l', 'j', 'tab'):
            self.pick = (self.pick + 1) % len(self.kinds)
        elif k == 'esc':
            self.app.pop()
        elif k == 'enter':
            kind = self.kinds[self.pick][0]
            if kind == 'recall':
                self.app.replace(Review(self.app, 'recall', '', practice=self.practice, prepare=False, urgent=False))
            else:
                self.app.replace(Edit(self.app, 'The line players read', 'One line, 8 to 120 characters, like: '
                                      'Fixed the theme editor closing by itself',
                                      lambda line: self.app.replace(Options(self.app, kind, line, self.practice)),
                                      lo=8, hi=120, preview=True))


# A one-line editor with a cursor ─────────────────────────────────────────────────────────────────────────────────
class Edit(Screen):
    takes_text = True

    def __init__(self, app, title, hint, done, text='', lo=1, hi=500, preview=False, allow_empty=False):
        super().__init__(app)
        self.title, self.hint, self.done, self.lo, self.hi = title, hint, done, lo, hi
        self.text, self.cursor, self.preview, self.allow_empty = text, len(text), preview, allow_empty
        self.original = text

    def ok(self):
        n = len(self.text.strip())
        return (self.allow_empty and n == 0) or self.lo <= n <= self.hi

    def draw(self, g, t):
        a = self.frame(g, t, self.title)
        card(g, a.y, a.x, a.w, 5, t, 'Type here', C.surface, focus=True)
        room = a.w - 8
        start = max(0, self.cursor - room + 1)
        shown = self.text[start:start + room]
        x = g.put(a.y + 2, a.x + 3, shown, C.text, C.surface)
        cx = a.x + 3 + width(self.text[start:self.cursor])
        under = self.text[self.cursor] if self.cursor < len(self.text) else ' '
        if int(t*2) % 2 == 0 or not self.app.focused or not PLAYFUL:
            g.put(a.y + 2, cx, under, C.bg, C.accent)
        del x
        n = len(self.text.strip())
        count = f'{n}/{self.hi}'
        chip(g, a.y + 4, a.x + a.w - width(count) - 6, count, C.ok if self.ok() else (C.warn if n else C.faint))
        if self.text != self.original and self.original:
            chip(g, a.y + 4, a.x + 3, 'changed', C.accent2)
        g.put(a.y + 6, a.x + 1, clip(self.hint, a.w - 2), C.muted)
        if n and not self.ok():
            g.put(a.y + 7, a.x + 1, f'Needs {self.lo} to {self.hi} characters.', C.warn)
        if self.preview and a.bottom - a.y > 14:
            self.mock(g, a, t)
        self.footer(g, [('enter', 'done', 'enter'), ('esc', 'back', 'esc'), ('⌥←→', 'by word', 'right'),
                        ('ctrl-u', 'clear', 'ctrl-u')])

    def mock(self, g, a, t):
        """How players will see it: a little update window."""
        w = min(56, a.w - 4)
        x = a.x + (a.w - w)//2
        y = a.y + 9
        g.put(y - 1, x, 'What players will see', C.faint)
        card(g, y, x, w, 6, t, '', C.raised)
        g.put(y + 1, x + 2, '●', C.err, C.raised)
        g.put(y + 1, x + 4, '●', C.warn, C.raised)
        g.put(y + 1, x + 6, '●', C.ok, C.raised)
        g.put(y + 1, x + 9, f'{C.name} has an update', C.text, C.raised, BOLD)
        g.put(y + 3, x + 3, '• ' + clip(self.text.strip() or '…', w - 8), C.text if self.text else C.faint, C.raised)
        g.put(y + 4, x + w - 14, ' Update now ', C.bg, C.accent, BOLD)

    def key(self, k):
        if k == 'esc':
            self.app.pop()
        elif k == 'enter':
            if self.ok():
                self.done(self.text.strip())
        elif k == 'left':
            self.cursor = max(0, self.cursor - 1)
        elif k == 'right':
            self.cursor = min(len(self.text), self.cursor + 1)
        elif k in ('home', 'ctrl-a'):
            self.cursor = 0
        elif k in ('end', 'ctrl-e'):
            self.cursor = len(self.text)
        elif k == 'word-left':
            m = [i.start() for i in re.finditer(r'\S+', self.text[:self.cursor])]
            self.cursor = m[-1] if m else 0
        elif k == 'word-right':
            m = re.search(r'\S+\s*', self.text[self.cursor:])
            self.cursor = self.cursor + m.end() if m else len(self.text)
        elif k == 'backspace' and self.cursor:
            self.text = self.text[:self.cursor - 1] + self.text[self.cursor:]
            self.cursor -= 1
        elif k == 'delete':
            self.text = self.text[:self.cursor] + self.text[self.cursor + 1:]
        elif k == 'ctrl-w':
            left = re.sub(r'\S+\s*$', '', self.text[:self.cursor])
            self.text, self.cursor = left + self.text[self.cursor:], len(left)
        elif k == 'ctrl-u':
            self.text, self.cursor = '', 0
        elif k == 'ctrl-k':
            self.text = self.text[:self.cursor]
        elif k.startswith('text:'):
            add = k[5:].replace('\n', ' ').replace('\r', ' ').replace('\t', ' ')
            self.text = self.text[:self.cursor] + add + self.text[self.cursor:]
            self.cursor += len(add)


class Options(Screen):
    def __init__(self, app, kind, note, practice):
        super().__init__(app)
        self.kind, self.note, self.practice = kind, note, practice
        self.opts = [['Prepare first', 'players see nothing until you let it out', False],
                     ['Urgent', 'players are hurt right now: everyone is asked to update', False]]

    def draw(self, g, t):
        a = self.frame(g, t, 'Anything special?')
        for i, (name, what, on) in enumerate(self.opts):
            y = a.y + i*3
            sel = i == self.pick
            card(g, y, a.x, a.w, 3, t, '', C.raised if sel else C.surface, focus=sel)
            bg = C.raised if sel else C.surface
            switch(g, y + 1, a.x + 3, on, t)
            g.put(y + 1, a.x + 9, name, C.text, bg, BOLD)
            g.put(y + 1, a.x + 26, clip(what, a.w - 29), C.muted if sel else C.faint, bg)
            for r in range(3):
                g.hit(y + r, a.x, a.x + a.w, ('toggle', i))
        g.put(a.y + 7, a.x + 1, 'Most updates need neither.', C.faint)
        self.footer(g, [('space', 'on / off', ' '), ('enter', 'see the plan', 'enter'), ('esc', 'back', 'esc')])

    def click(self, token):
        if token and token[0] == 'toggle':
            self.pick = token[1]
            self.key(' ')
        else:
            super().click(token)

    def hover(self, token):
        if token and token[0] == 'toggle':
            self.pick = token[1]

    def key(self, k):
        if k in ('up', 'k', 'down', 'j', 'tab'):
            self.pick = 1 - self.pick
        elif k == ' ':
            self.opts[self.pick][2] = not self.opts[self.pick][2]
        elif k == 'esc':
            self.app.pop()
        elif k == 'enter':
            self.app.replace(Review(self.app, self.kind, self.note, self.practice, self.opts[0][2], self.opts[1][2]))


# The plan, laid out ─────────────────────────────────────────────────────────────────────────────────────────────
KIND_COLOR = {'fix': 'ok', 'small': 'accent', 'big': 'info', 'recall': 'warn'}


class Review(Screen):
    """fork_ship.sh's plan, laid out as a card; then the go: type release (Enter for a practice run)."""
    takes_text = True

    def __init__(self, app, kind, note, practice, prepare, urgent):
        super().__init__(app)
        self.kind, self.note, self.practice, self.prepare, self.urgent = kind, note, practice, prepare, urgent
        self.flags = (['--prepare'] if prepare else []) + (['--urgent'] if urgent else [])
        self.job = Job(['plan', kind] + ([note] if note else []) + self.flags, '', app.wake)
        self.typed = ''

    def mood(self):
        return 'busy' if self.job.rc is None else ('sad' if self.job.rc else 'happy')

    def draw(self, g, t):
        what = 'Practice run' if self.practice else ('Follow Recall' if self.kind == 'recall' else 'Release')
        a = self.frame(g, t, f'{what}: the plan')
        plan = self.job.plan() if self.job.rc is not None else None
        if self.job.rc is None:
            g.put(a.y, a.x + 1, f'{spinner(t)} working out the plan…', C.accent2)
        elif plan and plan.get('run'):
            self.layout(g, a, plan, t)
        elif plan and not plan.get('run'):
            card(g, a.y, a.x, a.w, 4, t, 'Nothing to release', C.surface, accent=True)
            g.put(a.y + 1, a.x + 3, clip(plan.get('reason', '').capitalize() + '.', a.w - 6), C.text, C.surface)
            g.put(a.y + 2, a.x + 3, 'Nothing was started.', C.muted, C.surface)
        else:
            card(g, a.y, a.x, a.w, min(a.bottom - a.y - 2, len(self.job.lines) + 2), t, 'fork_ship.sh says')
            for i, line in enumerate(self.job.lines[:a.bottom - a.y - 4]):
                g.put(a.y + 1 + i, a.x + 3, clip(line, a.w - 6), C.err if self.job.rc else C.text, C.surface)
        ask = a.bottom - 1
        if self.job.rc == 0:
            if self.practice:
                g.put(ask, a.x + 1, 'Press enter to start the practice run. It publishes nothing.', C.accent2, None,
                      BOLD)
            else:
                x = g.put(ask, a.x + 1, 'Type ', C.text)
                x = g.put(ask, x, 'release', C.accent, None, BOLD)
                x = g.put(ask, x, ' and press enter to start it: ', C.text)
                x = g.put(ask, x, self.typed, C.glow, C.soft, BOLD)
                if int(t*2) % 2 == 0 or not PLAYFUL:
                    g.put(ask, x, ' ', C.bg, C.accent)
            self.footer(g, [('enter', 'start', 'enter'), ('esc', 'back', 'esc')])
        else:
            self.footer(g, [('esc', 'back', 'esc')])

    def layout(self, g, a, plan, t):
        version = plan.get('real_version', '')
        shown = players_version(version) if not RECALL else version
        h = 6
        card(g, a.y, a.x, a.w, h, t, '', C.surface, accent=True)
        x = big(g, a.y + 1, a.x + 3, shown, t, None if PLAYFUL else C.text) + 3
        if big_width(shown) > a.w - 30:
            x = g.put(a.y + 1, a.x + 3, shown, C.accent, C.surface, BOLD) + 3
        kind = plan.get('kind', self.kind)
        x = chip(g, a.y + 1, x, kind.upper(), getattr(C, KIND_COLOR.get(kind, 'accent')), solid=True)
        if plan.get('urgent'):
            x = chip(g, a.y + 1, x, 'URGENT', C.err, solid=True)
        if self.practice:
            x = chip(g, a.y + 1, x, 'PRACTICE', C.warn)
        if plan.get('prepare') and not self.practice:
            chip(g, a.y + 1, x, 'PREPARED FIRST', C.info)
        base = plan.get('base')
        ref = (plan.get('reference') or {}).get('version')
        engine = f'same engine as {players_version(ref)}' if ref else ''
        if kind == 'recall':
            engine = "Recall's own engine"
        sub = ' · '.join(p for p in (f'v{version}' if not version.startswith('v') else version,
                                     f'on Recall {base}' if base else '', engine) if p)
        g.put(a.y + 3, a.x + big_width(shown) + 6, clip(sub, a.w - big_width(shown) - 9), C.muted, C.surface)
        rows = []
        lines = (plan.get('note') or {}).get('en') or []
        rows.append(('Players read',
                     [('• ' + line, C.text) for line in lines] or [("(Recall's own notes)", C.muted)]))
        bases = plan.get('bases') or []
        chips = '  '.join('◆ ' + players_version(b) for b in bases)
        rows.append(('Small updates', [(chips or 'none: everyone downloads the full image', C.ok if bases else C.warn),
                                       ('everyone older downloads the full image, 251 MB', C.faint)]))
        quiet = plan.get('quiet_since')
        if kind in ('fix', 'small'):
            rows.append(('Quiet for', [(f'players on {players_version(quiet)} or newer' if quiet else 'nobody',
                                        C.text)]))
        if plan.get('prepare') and not self.practice:
            when = 'when you let it out (prepared)'
        elif plan.get('at'):
            when = f'at {plan["at"]} UTC'
        else:
            when = 'never: a practice run' if self.practice else 'as soon as it passes every check'
        rows.append(('Goes live', [(when, C.text)]))
        commits = plan.get('commits') or []
        more = [(f'+{len(commits) - 6} more', C.faint)] if len(commits) > 6 else []
        rows.append(('Contains', [(f'{len(commits)} commit{"s" if len(commits) != 1 else ""}', C.text)] +
                     [(c, C.muted) for c in commits[:6]] + more))
        y = a.y + h + 1
        for label, values in rows:
            for i, (value, color) in enumerate(values):
                if y >= a.bottom - 2:
                    break
                if i == 0:
                    g.put(y, a.x + 1, label, C.faint)
                if label == 'Contains' and i > 0 and ' ' in value:
                    sha, subject = value.split(' ', 1)
                    g.put(y, a.x + 17, sha, C.accent2 if PLAYFUL else C.accent)
                    g.put(y, a.x + 26, clip(subject, a.w - 27), color)
                else:
                    g.put(y, a.x + 17, clip(value, a.w - 18), color)
                y += 1
        for warning in plan.get('warnings') or []:
            if y < a.bottom - 2:
                g.put(y, a.x + 1, '⚠ ', C.warn, None, BOLD)
                g.put(y, a.x + 3, clip(warning, a.w - 4), C.warn, None, CURLY)
                y += 1

    def key(self, k):
        if k == 'esc':
            self.job.stop()
            self.app.pop()
        elif k == 'backspace':
            self.typed = self.typed[:-1]
        elif k.startswith('text:') and not self.practice:
            self.typed = (self.typed + k[5:])[:12]
        elif k == 'enter' and self.job.rc == 0:
            if self.practice:
                args = ['try', self.kind] + ([self.note] if self.note else []) + self.flags
                self.app.replace(Run(self.app, 'Practice run', args, answer=''))
            elif self.typed.strip() == 'release':
                args = [self.kind] + ([self.note] if self.note else []) + self.flags
                self.app.replace(Run(self.app, 'Release', args, answer='release\n'))


# The run, live ──────────────────────────────────────────────────────────────────────────────────────────────────
class Run(Screen):
    """A release run: every job on a timeline, a big percentage, the current step, and a party at the end."""

    def __init__(self, app, title, args, answer='', run_id=None):
        super().__init__(app)
        self.title = title
        self.job = Job(args, answer, app.wake) if args else None
        self.run_id = run_id
        self.run, self.jobs = None, []
        self.fetched, self.busy, self.ended, self.notified, self.note = 0.0, False, None, False, ''
        self.demo_start = time.time()
        first = (args or [''])[0]
        self.demo_kind = 'try' if first == 'try' else first
        self.demo_fail = bool(args and any('oops' in a.lower() for a in args))
        if RECALL and args:
            self.run_id = 'local'

    def outcome(self):
        if self.run and self.run.get('status') == 'completed':
            return self.run.get('conclusion') or 'failure'
        if self.job and self.job.rc not in (None, 0) and not self.run_id:
            return 'failure'
        return None

    def mood(self):
        state = self.outcome()
        return 'proud' if state == 'success' else 'sad' if state else 'busy'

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
                self.app.notify(C.name, f'{self.title}: done!' if state == 'success' else f'{self.title} stopped.')
        elif not state and self.run_id:
            self.app.progress(run_progress(self.jobs))
            self.app.title(f'{C.name} · {int(run_progress(self.jobs)*100)}%')

    def _poll(self):
        if DEMO:
            self.run, self.jobs = demo_run(self.demo_start, self.demo_kind, self.demo_fail)
        else:
            try:
                self.run = gh(f'repos/{REPO}/actions/runs/{self.run_id}')
                self.jobs = gh(f'repos/{REPO}/actions/runs/{self.run_id}/jobs?per_page=50').get('jobs', [])
                self.note = ''
            except Exception as e:  # noqa: BLE001
                self.note = f'GitHub did not answer ({e}); trying again.'
        self.fetched = time.monotonic()
        self.busy = False
        self.app.wake()

    def url(self):
        return f'https://github.com/{REPO}/actions/runs/{self.run_id}'

    def draw(self, g, t):
        a = self.frame(g, t)
        state = self.outcome()
        frac = 1.0 if state == 'success' else run_progress(self.jobs)
        pct = f'{int(frac*100)}%'
        big(g, a.y, a.x + 1, pct, t, C.err if state and state != 'success' else (None if PLAYFUL else C.text))
        x = a.x + big_width('100%') + 4
        g.put(a.y, x, self.title, C.text, None, BOLD)
        if self.run_id == 'local':
            g.put(a.y + 1, x, 'on this Mac', C.muted)
        elif self.run_id:
            g.link(a.y + 1, x, self.url(), clip(self.url().replace('https://', ''), a.w - x + a.x - 1), C.accent2)
        elif self.job:
            g.put(a.y + 1, x, f'{spinner(t)} checking the branch, the push check and the plan…', C.accent2)
        if self.run:
            g.put(a.y + 2, x, f'started {ago(self.run.get("created_at"))}', C.faint)
        bar(g, a.y + 4, a.x + 1, a.w - 2, frac, t, error=bool(state and state != 'success'))
        y = a.y + 6
        by = {j.get('name'): j for j in self.jobs}
        tl_w = 40 if a.w >= 84 else a.w
        for i, (name, label, _) in enumerate(JOBS):
            yy = y + i
            if yy > a.bottom:
                break
            j = by.get(name)
            icon, color, info = '○', C.faint, ''
            if j:
                st, co = j.get('status'), j.get('conclusion')
                if st == 'completed':
                    icon, color, info = {'success': ('✓', C.ok, took(j)), 'skipped': ('–', C.faint, 'not needed'),
                                         'cancelled': ('✗', C.warn, 'cancelled')}.get(co, ('✗', C.err, co or 'failed'))
                elif st == 'in_progress':
                    icon, color, info = spinner(t), C.accent, 'working'
                else:
                    icon, color = '◌', C.info
                    info = 'waiting for a Mac…' if seconds_ago(j.get('created_at')) > 90 else 'queued'
            g.put(yy, a.x + 1, icon, color, None, BOLD)
            live = bool(j and j.get('status') == 'in_progress')
            g.put(yy, a.x + 3, label, C.text if j else C.faint, None, BOLD if live else 0)
            dots = tl_w - 4 - width(label) - width(info) - 2
            g.put(yy, a.x + 4 + width(label), ' ' + '·'*max(0, dots), C.line)
            g.put(yy, a.x + tl_w - width(info), info, C.err if color == C.err else C.muted)
        if tl_w < a.w:
            self.panel(g, Area(x=a.x + tl_w + 3, y=y, w=a.w - tl_w - 3, bottom=a.bottom), t, state)
        if state == 'success' and PLAYFUL:
            party(g, t - (t if self.ended is None else self.ended))
        hints = [('esc', 'back', 'esc')]
        if not RECALL:
            hints = [('o', 'open', 'o'), ('c', 'copy link', 'c')] + hints
        if state and state != 'success' and self.reruns():
            hints.insert(0, ('r', 're-run what stopped', 'r'))
        self.footer(g, hints)

    def panel(self, g, a, t, state):
        h = a.bottom - a.y + 1
        if state == 'success':
            practice = bool(self.job and self.job.args and self.job.args[0] == 'try')
            prepared = bool(self.job and '--prepare' in self.job.args)
            head = ('Practice run passed' if practice else 'Ready, waiting for you' if prepared else
                    'Published' if self.job else 'The run went through')
            body = ('Nothing was published. The files can be downloaded from the run for a day.' if practice else
                    'Players see nothing yet. Let it out from the menu when you are happy.' if prepared else
                    'Players are offered it now.' if self.job else 'Every step passed.')
            card(g, a.y, a.x, a.w, min(h, 6), t, '', C.surface, accent=True)
            if PLAYFUL:
                g.paint(a.y + 1, a.x + 2, '✦ ' + head + ' ✦', lambda i: grad(i/20 - t*0.5), C.surface, BOLD)
            else:
                g.put(a.y + 1, a.x + 2, '✓ ' + head, C.ok, C.surface, BOLD)
            for i, line in enumerate(wrap(body, a.w - 4)[:3]):
                g.put(a.y + 2 + i, a.x + 2, line, C.muted, C.surface)
            return
        if state:
            card(g, a.y, a.x, a.w, min(h, 7), t, 'It stopped', C.surface, accent=True)
            for i, line in enumerate(wrap(self.why(), a.w - 4)[:4]):
                g.put(a.y + 1 + i, a.x + 2, line, C.text, C.surface)
            if self.reruns():
                g.put(a.y + 5, a.x + 2, 'Press r to re-run what stopped.', C.accent2, C.surface)
            return
        name, step = current_step(self.jobs)
        card(g, a.y, a.x, a.w, min(h, 6), t, 'Now', C.surface)
        label = dict((n, lab) for n, lab, _ in JOBS).get(name, '')
        if label:
            g.put(a.y + 1, a.x + 2, label, C.text, C.surface, BOLD)
            g.put(a.y + 2, a.x + 2, clip(step or 'working', a.w - 4), C.muted, C.surface)
        else:
            queued = any(j.get('status') == 'queued' for j in self.jobs)
            g.put(a.y + 1, a.x + 2, 'waiting for a GitHub Mac…' if queued else 'getting ready…', C.muted, C.surface)
        if self.note:
            g.put(a.y + 4, a.x + 2, clip(self.note, a.w - 4), C.warn, C.surface)
        log = (self.job.lines if self.job else [])[-max(0, h - 8):]
        for i, line in enumerate(log):
            g.put(a.y + 7 + i, a.x, clip(line, a.w), C.faint)

    def why(self):
        failed = [j for j in self.jobs if j.get('conclusion') == 'failure']
        cancelled = [j for j in self.jobs if j.get('conclusion') == 'cancelled']
        names = dict((n, lab) for n, lab, _ in JOBS)
        if failed:
            return f'{names.get(failed[0].get("name"), failed[0].get("name"))} failed. Open it to see why; ' \
                   'nothing was published.'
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
            self.app.title(C.name)
            self.app.store.refresh()
            self.app.pop()
        elif k == 'o' and self.run_id and not DEMO:
            subprocess.run(['open', self.url()], capture_output=True)
        elif k == 'c' and self.run_id:
            self.app.copy(self.url())
            self.note = 'Copied the link.'
        elif k == 'r' and self.outcome() not in (None, 'success') and self.reruns():
            if DEMO:
                self.demo_start, self.demo_fail = time.time(), False
                self.note = 'Re-running what stopped… (demo)'
            else:
                path = f'repos/{REPO}/actions/runs/{self.run_id}/rerun-failed-jobs'
                out = subprocess.run(['gh', 'api', '-X', 'POST', path], capture_output=True, text=True)
                if out.returncode:
                    self.note = (out.stderr or out.stdout).strip()[:200] or 'GitHub said no.'
                    return
                self.note = 'Re-running what stopped…'
            self.run, self.jobs, self.ended, self.notified, self.fetched = None, [], None, False, 0.0


_CONFETTI = {}


def party(g, age):
    """Confetti for four seconds; a bunny hops along the bottom."""
    key = (g.w, g.h)
    if key not in _CONFETTI:
        rnd = random.Random(7)
        _CONFETTI.clear()
        _CONFETTI[key] = [(rnd.random()*g.w, rnd.random()*-g.h, 4 + rnd.random()*8, rnd.random()*6.28,
                           rnd.choice('✦✧⋆*+°·'), rnd.choice(C.gradient + [C.ok, C.glow])) for _ in range(70)]
    if age < 5:
        for x0, y0, speed, phase, ch, color in _CONFETTI[key]:
            yy = int(y0 + age*speed*2.2)
            if 0 <= yy < g.h - 1:
                g.put(yy, int(x0 + math.sin(age*3 + phase)*2), ch, color, None, BOLD)
    if age < 6:
        hx = int((age*14) % (g.w + 10)) - 5
        hy = g.h - 3 - (1 if int(age*5) % 2 else 0)
        if RECALL:
            rows, colors = recall_mark(age, False)
        else:
            rows, colors = bunny_rows(age, 'proud'), BUNNY_COLORS
        sprite(g, hy - 5, hx, rows, colors)


# Status, laid out ───────────────────────────────────────────────────────────────────────────────────────────────
class Status(Screen):
    """fork_ship.sh status, as a table: what every installed version downloads, and the doctor's verdict."""

    def __init__(self, app):
        super().__init__(app)
        self.job = Job(['status'], '', app.wake)
        self.scroll = 0

    def mood(self):
        return 'busy' if self.job.rc is None else 'happy'

    def parsed(self):
        live, extra, waiting, versions, warnings, langs, verdict = '', '', [], [], [], [], ''
        for line in self.job.lines:
            s = line.strip()
            m = re.match(r'Live: (\S+) \((.*)\)', s)
            if m:
                live, verdict = m.group(1), m.group(2)
                continue
            m = re.match(r'(\d[\d,]*) downloads', s)
            if m:
                extra = m.group(1)
                continue
            m = re.match(r'(Prepared|Pulled): (.*)', s)
            if m:
                waiting.append((m.group(1), m.group(2)))
                continue
            m = re.match(r'on (\S+)\s+-> (patch|full image) ([\d,]+) bytes(.*)', s)
            if m:
                versions.append((m.group(1), m.group(2), int(m.group(3).replace(',', '')), m.group(4)))
                continue
            m = re.match(r'(en|zh-Hans|ko)\s+(\[.*\])', s)
            if m:
                try:
                    first = json.loads(m.group(2).replace("'", '"'))
                except ValueError:
                    first = [m.group(2)]
                langs.append((m.group(1), first))
                continue
            if s.startswith('warning:'):
                warnings.append(s[8:].strip())
        return live, extra, waiting, versions, warnings, langs, verdict

    def draw(self, g, t):
        a = self.frame(g, t, 'Status & health')
        if self.job.rc is None:
            g.put(a.y, a.x + 1, f'{spinner(t)} asking GitHub and the doctor…', C.accent2)
            self.footer(g, [('esc', 'back', 'esc')])
            return
        live, downloads, waiting, versions, warnings, langs, verdict = self.parsed()
        if not live and not versions:
            for i, line in enumerate(self.job.lines[self.scroll:self.scroll + a.bottom - a.y]):
                g.put(a.y + i, a.x + 1, clip(line, a.w - 2), C.text)
            self.footer(g, [('↑↓', 'scroll', 'down'), ('esc', 'back', 'esc')])
            return
        x = chip(g, a.y, a.x + 1, 'LIVE ' + players_version(live), C.accent, solid=True)
        x = chip(g, a.y, x, verdict.upper() if verdict == 'ok' else 'BROKEN', C.ok if verdict == 'ok' else C.err)
        if downloads:
            x = g.put(a.y, x, f'{downloads} downloads', C.muted) + 2
        for what, tag in waiting:
            x = chip(g, a.y, x, f'{what.upper()} {tag}', C.info)
        y = a.y + 2
        for code, lines in langs:
            name = {'en': 'English', 'zh-Hans': '中文', 'ko': '한국어'}.get(code, code)
            g.put(y, a.x + 1, name, C.faint)
            g.put(y, a.x + 10, clip(' · '.join(lines), a.w - 11), C.text)
            y += 1
        y += 1
        card(g, y, a.x, a.w, len(versions) + 3, t, 'What each installed version downloads', C.surface)
        biggest = max([v[2] for v in versions] or [1])
        for i, (version, how, size, _) in enumerate(versions):
            yy = y + 1 + i
            g.put(yy, a.x + 2, players_version(version), C.text, C.surface, BOLD)
            small = how == 'patch'
            room = a.w - 40
            n = max(1, int(room*math.log10(max(10, size))/math.log10(max(10, biggest))))
            g.put(yy, a.x + 14, '█'*n, C.ok if small else C.warn, C.surface)
            label = f'{size/1e6:.1f} MB' if size >= 1e6 else f'{size/1e3:.0f} KB'
            g.put(yy, a.x + 15 + room, f'{"small update" if small else "full image":>12} {label:>9}',
                  C.ok if small else C.warn, C.surface)
        y += len(versions) + 4
        for warning in warnings:
            if y >= a.bottom:
                break
            g.put(y, a.x + 1, '⚠ ', C.warn, None, BOLD)
            g.put(y, a.x + 3, clip(warning, a.w - 4), C.warn, None, CURLY)
            y += 1
        self.footer(g, [('esc', 'back', 'esc'), ('r', 'refresh', 'r')])

    def key(self, k):
        if k in ('esc', 'q', 'enter'):
            self.job.stop()
            self.app.pop()
        elif k == 'r' and self.job.rc is not None:
            self.job = Job(['status'], '', self.app.wake)
        elif k in ('up', 'k'):
            self.scroll = max(0, self.scroll - 1)
        elif k in ('down', 'j'):
            self.scroll += 1


# Release notes ──────────────────────────────────────────────────────────────────────────────────────────────────
LANGS = [('en', 'English', 8), ('zh', '中文', 2), ('ko', '한국어', 2)]


class Notes(Screen):
    """Every line of a release page, in three languages, plus its heads-up line; edit, add, remove, reorder."""

    def __init__(self, app, release):
        super().__init__(app)
        self.release = release
        self.tag = release['tag_name']
        self.lang = 0
        self.loaded = False
        self.error = ''
        self.before = None
        self.lines = {'en': [], 'zh': [], 'ko': []}
        self.issue = ''
        self.legacy = False
        threading.Thread(target=self._load, daemon=True).start()

    def _load(self):
        try:
            body = release_body(self.release)
            page = parse_notes(body)
            self.lines = {k: list(page[k]) for k in ('en', 'zh', 'ko')}
            self.issue, self.legacy = page['issue'], page['legacy']
            self.before = json.loads(json.dumps({'lines': self.lines, 'issue': self.issue}))
            self.loaded = True
        except Exception as e:  # noqa: BLE001
            self.error = str(e)
        self.app.wake()

    def mood(self):
        return 'busy' if not self.loaded else 'happy'

    def current(self):
        return self.lines[LANGS[self.lang][0]]

    def changed(self):
        return self.before is not None and {'lines': self.lines, 'issue': self.issue} != self.before

    def draw(self, g, t):
        a = self.frame(g, t, f'Release notes · {players_version(self.tag)}  ({self.tag})')
        if self.error:
            g.put(a.y, a.x + 1, clip('✗ ' + self.error, a.w - 2), C.err)
            self.footer(g, [('esc', 'back', 'esc')])
            return
        if not self.loaded:
            g.put(a.y, a.x + 1, f'{spinner(t)} reading the page…', C.accent2)
            self.footer(g, [('esc', 'back', 'esc')])
            return
        x = a.x + 1
        for i, (code, name, _) in enumerate(LANGS):
            sel = i == self.lang
            count = len(self.lines[code])
            label = f' {name} {count} '
            start = x
            if sel:
                x = g.put(a.y, x, label, C.bg, C.accent, BOLD)
            else:
                x = g.put(a.y, x, label, C.muted if count else C.faint, C.surface)
            g.hit(a.y, start, x, ('lang', i))
            x += 1
        if self.changed():
            chip(g, a.y, a.x + a.w - 18, '● unsaved changes', C.accent2)
        lines = self.current()
        h = max(4, min(len(lines) + 2, a.bottom - a.y - 7))
        code = LANGS[self.lang][0]
        title = 'What players read' + (' (empty: they see the English lines)' if not lines and code != 'en' else '')
        card(g, a.y + 2, a.x, a.w, h, t, title, C.surface, focus=True)
        first = max(0, self.pick - (h - 3))
        before = self.before['lines'][code] if self.before else []
        for i, line in enumerate(lines[first:first + h - 2]):
            n = first + i
            yy = a.y + 3 + i
            sel = n == self.pick
            bg = C.raised if sel else C.surface
            if sel:
                g.fill(yy, a.x + 1, a.w - 2, 1, bg)
                g.put(yy, a.x + 2, '❯', C.accent, bg, BOLD)
            mark = '' if line in before else ('+' if len(lines) > len(before) else '●')
            g.put(yy, a.x + 4, '•', C.accent2 if PLAYFUL else C.muted, bg)
            g.put(yy, a.x + 6, clip(line, a.w - 12), C.text, bg)
            if mark:
                g.put(yy, a.x + a.w - 4, mark, C.ok if mark == '+' else C.accent2, bg, BOLD)
            g.hit(yy, a.x + 1, a.x + a.w - 1, ('pick', n))
        if not lines:
            g.put(a.y + 3, a.x + 4, 'No lines yet. Press a to add one.', C.faint, C.surface)
        iy = a.y + 2 + h + 1
        card(g, iy, a.x, a.w, 3, t, 'Heads-up line', C.surface)
        if self.legacy:
            g.put(iy + 1, a.x + 3, clip('This page is from before the new pipeline, so it cannot have one.', a.w - 6),
                  C.faint, C.surface)
        else:
            g.put(iy + 1, a.x + 3, clip(self.issue or 'none · press i to add one', a.w - 6),
                  C.warn if self.issue else C.faint, C.surface)
        hints = [('enter', 'edit', 'enter'), ('a', 'add', 'a'), ('d', 'delete', 'd'), ('⇧↑↓', 'move', 'K'),
                 ('tab', 'language', 'tab'), ('i', 'heads-up', 'i'), ('s', 'save', 's'), ('esc', 'back', 'esc')]
        self.footer(g, hints)

    def click(self, token):
        if token and token[0] == 'lang':
            self.lang, self.pick = token[1], 0
        else:
            super().click(token)

    def hover(self, token):
        if token and token[0] == 'pick':
            self.pick = token[1]

    def key(self, k):
        if not self.loaded:
            if k == 'esc':
                self.app.pop()
            return
        lines = self.current()
        code, name, lo = LANGS[self.lang]
        if k in ('up', 'k'):
            self.pick = max(0, self.pick - 1)
        elif k in ('down', 'j'):
            self.pick = min(max(0, len(lines) - 1), self.pick + 1)
        elif k in ('tab', 'right', 'l'):
            self.lang, self.pick = (self.lang + 1) % 3, 0
        elif k in ('left', 'h'):
            self.lang, self.pick = (self.lang - 1) % 3, 0
        elif k in ('K', 'shift-up') and 0 < self.pick < len(lines):
            lines[self.pick - 1], lines[self.pick] = lines[self.pick], lines[self.pick - 1]
            self.pick -= 1
        elif k in ('J', 'shift-down') and self.pick < len(lines) - 1:
            lines[self.pick + 1], lines[self.pick] = lines[self.pick], lines[self.pick + 1]
            self.pick += 1
        elif k == 'enter' and lines:
            n = self.pick

            def done(text, n=n):
                lines[n] = text
                self.app.pop()
            self.app.push(Edit(self.app, f'{name} line {n + 1}', 'Change it and press enter. Esc keeps the old line.',
                               done, text=lines[n], lo=lo, hi=120))
        elif k == 'a':
            def add(text):
                lines.insert(min(len(lines), self.pick + 1) if lines else 0, text)
                self.pick = min(len(lines) - 1, self.pick + (1 if len(lines) > 1 else 0))
                self.app.pop()
            self.app.push(Edit(self.app, f'A new {name} line', 'One line players read.', add, lo=lo, hi=120))
        elif k == 'd' and lines:
            if code == 'en' and len(lines) == 1:
                return  # a page needs at least one English line
            del lines[self.pick]
            self.pick = max(0, min(self.pick, len(lines) - 1))
        elif k == 'i' and not self.legacy:
            def set_issue(text):
                self.issue = text
                self.app.pop()
            self.app.push(Edit(self.app, 'Heads-up line', 'Shown on the live release, like: Theme editor can close. '
                               'Fix soon. Empty removes it.', set_issue, text=self.issue, lo=2, hi=140,
                               allow_empty=True))
        elif k == 's' and self.changed():
            self.app.push(SaveNotes(self.app, self))
        elif k in ('esc', 'q'):
            self.app.pop()


def release_body(release):
    if release.get('body') is not None:
        return release['body']
    return gh(f'repos/{REPO}/releases/tags/{release["tag_name"]}').get('body') or ''


class SaveNotes(Screen):
    """What changes, side by side with what was there; then type save."""
    takes_text = True

    def __init__(self, app, notes):
        super().__init__(app)
        self.notes = notes
        self.typed = ''

    def commands(self):
        n = self.notes
        cmds = []
        before = n.before['lines']
        if n.lines != before:
            args = ['note', n.tag]
            for code, flag in (('en', '--line'), ('zh', '--zh-line'), ('ko', '--ko-line')):
                for line in n.lines[code]:
                    args += [flag, line]
            cmds.append(args)
        if n.issue != n.before['issue']:
            cmds.append(['issue', n.issue] if n.issue else ['issue', '--clear'])
        return cmds

    def draw(self, g, t):
        n = self.notes
        a = self.frame(g, t, f'Save the notes of {players_version(n.tag)}?')
        y = a.y
        for code, name, _ in LANGS:
            old, new = n.before['lines'][code], n.lines[code]
            if old == new:
                continue
            g.put(y, a.x + 1, name, C.text, None, BOLD)
            y += 1
            for line in old:
                if line not in new and y < a.bottom - 4:
                    g.put(y, a.x + 3, '− ' + clip(line, a.w - 6), C.err)
                    y += 1
            for line in new:
                if line not in old and y < a.bottom - 4:
                    g.put(y, a.x + 3, '+ ' + clip(line, a.w - 6), C.ok)
                    y += 1
            if [x for x in new if x in old] != [x for x in old if x in new]:
                g.put(y, a.x + 3, '↕ the order changed', C.info)
                y += 1
            y += 1
        if n.issue != n.before['issue']:
            g.put(y, a.x + 1, 'Heads-up line', C.text, None, BOLD)
            if n.before['issue']:
                g.put(y + 1, a.x + 3, '− ' + clip(n.before['issue'], a.w - 6), C.err)
                y += 1
            if n.issue:
                g.put(y + 1, a.x + 3, '+ ' + clip(n.issue, a.w - 6), C.ok)
                y += 1
            y += 2
        en_changed = n.lines['en'] != n.before['lines']['en']
        others_same = all(n.lines[c] == n.before['lines'][c] for c in ('zh', 'ko'))
        empty = [name for code, name, _ in LANGS if code != 'en' and not n.lines[code]]
        if n.lines != n.before['lines'] and empty:
            g.put(y, a.x + 1, f'◆ {" and ".join(empty)} have no lines of their own: they get the English ones.',
                  C.info)
            y += 1
        if en_changed and others_same and (n.lines['zh'] or n.lines['ko']):
            g.put(y, a.x + 1, '⚠ The English lines changed but 中文 and 한국어 did not: they still say the old lines.',
                  C.warn)
            y += 1
        ask = a.bottom - 1
        x = g.put(ask, a.x + 1, 'Type ', C.text)
        x = g.put(ask, x, 'save', C.accent, None, BOLD)
        x = g.put(ask, x, ' and press enter: ', C.text)
        x = g.put(ask, x, self.typed, C.glow, C.soft, BOLD)
        g.put(ask, x, ' ', C.bg, C.accent)
        self.footer(g, [('enter', 'save', 'enter'), ('esc', 'keep editing', 'esc')])

    def key(self, k):
        if k == 'esc':
            self.app.pop()
        elif k == 'backspace':
            self.typed = self.typed[:-1]
        elif k.startswith('text:'):
            self.typed = (self.typed + k[5:])[:12]
        elif k == 'enter' and self.typed.strip() == 'save':
            n = self.notes
            self.app.pop()  # this screen
            self.app.pop()  # the editor
            self.app.push(Output(self.app, f'Saving the notes of {players_version(n.tag)}', self.commands(), ''))


# Small screens ──────────────────────────────────────────────────────────────────────────────────────────────────
class Output(Screen):
    """A short fork_ship.sh command (promote, pull, note, issue): a spinner, then what it said."""

    def __init__(self, app, title, commands, answer):
        super().__init__(app)
        self.title = title
        self.job = Job(commands, answer, app.wake)
        self.ended = None

    def mood(self):
        return 'busy' if self.job.rc is None else ('proud' if self.job.rc == 0 else 'sad')

    def tick(self):
        if self.job.rc is not None and self.ended is None:
            self.ended = self.app.clock()
            self.app.store.refresh()

    def draw(self, g, t):
        a = self.frame(g, t, self.title)
        room = max(3, a.bottom - a.y - 3)
        card(g, a.y, a.x, a.w, min(room, len(self.job.lines) + 3), t, 'Working' if self.job.rc is None else 'Done'
             if self.job.rc == 0 else 'It did not work', C.surface)
        if self.job.rc is None:
            g.put(a.y + 1, a.x + 3, f'{spinner(t)} one moment…', C.accent2, C.surface)
        for i, line in enumerate(self.job.lines[-(room - 3):]):
            g.put(a.y + 1 + i + (1 if self.job.rc is None else 0), a.x + 3, clip(line, a.w - 6),
                  C.err if self.job.rc else C.text, C.surface)
        if self.job.rc is not None:
            ok = self.job.rc == 0
            g.put(a.bottom - 1, a.x + 1, '✓ Done.' if ok else '✗ That did not work; the lines above say why.',
                  C.ok if ok else C.err, None, BOLD)
            if ok and PLAYFUL and self.ended is not None:
                party(g, t - self.ended + 3)  # only the hopping bunny
        self.footer(g, [('esc', 'back', 'esc')])

    def key(self, k):
        if k in ('esc', 'q', 'enter') and self.job.rc is not None:
            self.app.pop()
        elif k == 'esc':
            self.job.stop()
            self.app.pop()


class Confirm(Screen):
    takes_text = True

    def __init__(self, app, title, word, explain, commands, answer):
        super().__init__(app)
        self.title, self.word, self.explain, self.commands, self.answer = title, word, explain, commands, answer
        self.typed = ''

    def draw(self, g, t):
        a = self.frame(g, t, self.title)
        lines = wrap(self.explain, a.w - 6)
        card(g, a.y, a.x, a.w, len(lines) + 2, t, 'Careful', C.surface, accent=True)
        for i, line in enumerate(lines):
            g.put(a.y + 1 + i, a.x + 3, line, C.text, C.surface)
        y = a.y + len(lines) + 3
        x = g.put(y, a.x + 1, 'Type ', C.text)
        x = g.put(y, x, self.word, C.accent, None, BOLD)
        x = g.put(y, x, ' and press enter: ', C.text)
        x = g.put(y, x, self.typed, C.glow, C.soft, BOLD)
        if int(t*2) % 2 == 0 or not PLAYFUL:
            g.put(y, x, ' ', C.bg, C.accent)
        self.footer(g, [('enter', 'do it', 'enter'), ('esc', 'never mind', 'esc')])

    def key(self, k):
        if k == 'esc':
            self.app.pop()
        elif k == 'backspace':
            self.typed = self.typed[:-1]
        elif k.startswith('text:'):
            self.typed = (self.typed + k[5:])[:12]
        elif k == 'enter' and self.typed.strip() == self.word:
            self.app.replace(Output(self.app, self.title, self.commands, self.answer))


class Choose(Screen):
    def __init__(self, app, title, choices, done):
        super().__init__(app)
        self.title, self.choices, self.done = title, choices, done

    def draw(self, g, t):
        a = self.frame(g, t, self.title)
        for i, (_, label) in enumerate(self.choices):
            sel = i == self.pick
            y = a.y + i*2
            if sel:
                g.fill(y, a.x, a.w, 1, C.soft)
            g.put(y, a.x + 1, '❯' if sel else ' ', C.accent, None, BOLD)
            g.put(y, a.x + 3, clip(label, a.w - 4), C.text if sel else C.muted, None, BOLD if sel else 0)
            g.hit(y, a.x, a.x + a.w, ('pick', i))
        self.footer(g, [('↑↓', 'move', 'down'), ('enter', 'choose', 'enter'), ('esc', 'back', 'esc')])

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

    def mood(self):
        return 'sleep'

    def draw(self, g, t):
        a = self.frame(g, t, self.title)
        g.put(a.y, a.x + 1, clip(self.text, a.w - 2), C.text)
        self.footer(g, [('enter', 'ok', 'enter')])

    def key(self, k):
        if k in ('enter', 'esc', 'q'):
            self.app.pop()


HELP = [
    ('↑ ↓  or  j k', 'move'), ('enter', 'choose / start'), ('esc', 'back'), ('mouse', 'point and click'),
    ('q', 'quit from the menu'), ('r', 'refresh, or re-run what stopped'), ('o', 'open the run on GitHub'),
    ('c', 'copy the run link'), ('?', 'this help'),
]


def help_overlay(g, t):
    w, h = 50, len(HELP) + 4
    x, y = (g.w - w)//2, (g.h - h)//2
    card(g, y, x, w, h, t, 'Keys', C.raised, focus=True)
    for i, (k, what) in enumerate(HELP):
        g.put(y + 2 + i, x + 3, k, C.accent2, C.raised, BOLD)
        g.put(y + 2 + i, x + 20, what, C.text, C.raised)


def wipe(g, age, length=0.28):
    """A new screen slides in from the left below the header, behind a glowing gradient edge."""
    if age >= length or not PLAYFUL:
        return
    edge = int(g.w*age/length)
    for y in range(7, g.h - 1):
        for x in range(max(0, edge), g.w):
            g.cells[y][x] = (' ', C.text, g.under(y), 0)
        if 0 <= edge < g.w:
            g.put(y, edge, '▌', grad(y/g.h + age))
    g.hits = [h for h in g.hits if h[0] < 7 or h[2] <= edge]


# ── keys and the mouse ───────────────────────────────────────────────────────────────────────────────────────────
SEQUENCES = {
    '\x1b[A': 'up', '\x1b[B': 'down', '\x1b[C': 'right', '\x1b[D': 'left', '\x1bOA': 'up', '\x1bOB': 'down',
    '\x1bOC': 'right', '\x1bOD': 'left', '\x1b[5~': 'pgup', '\x1b[6~': 'pgdn', '\x1b[H': 'home', '\x1b[F': 'end',
    '\x1b[1~': 'home', '\x1b[4~': 'end', '\x1b[3~': 'delete', '\x1b[I': 'focus-in', '\x1b[O': 'focus-out',
    '\x1b[Z': 'tab', '\x1b[1;3D': 'word-left', '\x1b[1;3C': 'word-right', '\x1bb': 'word-left',
    '\x1bf': 'word-right', '\x1b[1;2A': 'shift-up', '\x1b[1;2B': 'shift-down', '\x1b\x7f': 'ctrl-w',
}
CONTROLS = {'\x01': 'ctrl-a', '\x03': 'ctrl-c', '\x05': 'ctrl-e', '\x0b': 'ctrl-k', '\x15': 'ctrl-u', '\x17': 'ctrl-w'}


def parse_keys(data):
    """Raw terminal input to a list of events: key names, 'text:<chars>', ('mouse', button, x, y, pressed)."""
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
            m = re.match(r'\x1b\[<(\d+);(\d+);(\d+)([Mm])', data[i:])
            if m:
                out.append(('mouse', int(m.group(1)), int(m.group(2)) - 1, int(m.group(3)) - 1, m.group(4) == 'M'))
                i += len(m.group(0))
                continue
            for seq, name in SEQUENCES.items():
                if data.startswith(seq, i):
                    out.append(name)
                    i += len(seq)
                    break
            else:
                # Replies we did not ask to see (image acknowledgements, colour reports) are dropped whole.
                m = (re.match(r'\x1b[_P\]][^\x07\x1b]*(\x07|\x1b\\)', data[i:]) or
                     re.match(r'\x1b\[[0-9;?<>=]*[ -/]*[@-~]', data[i:]))
                if m:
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
        elif ch in CONTROLS:
            out.append(CONTROLS[ch])
        elif ch >= ' ':
            out.append('text:' + ch)
        i += 1
    return out


def as_command(k):
    """'text:q' is also the command q on screens that take no text."""
    return k[5:] if isinstance(k, str) and k.startswith('text:') and len(k) == 6 else k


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
        self.last_progress, self.progress_sent = 'unset', 0.0
        self.changed = -9.0
        self.grid = None
        self.helping = False
        self.pointer = ''
        self.placed = []
        self.sent_images = set()
        self.out = sys.stdout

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

    # Terminal extras: other terminals ignore what they do not know.
    def write(self, text):
        if self.out.isatty():
            self.out.write(text)
            self.out.flush()

    def progress(self, value):
        """The tab's progress bar (OSC 9;4). Ghostty forgets it after about 15 s, so it is re-sent every second."""
        now = time.monotonic()
        if value == self.last_progress and (value is None or now - self.progress_sent < 1):
            return
        self.last_progress, self.progress_sent = value, now
        if value is None:
            self.write('\x1b]9;4;0;0\x1b\\')
        elif value == 'error':
            self.write('\x1b]9;4;2;100\x1b\\')
        else:
            self.write(f'\x1b]9;4;1;{int(value*100)}\x1b\\')

    def notify(self, title, body):
        if GHOSTTY or KITTY:
            self.write(f'\x1b]777;notify;{title};{body}\x1b\\')
        if not self.focused:
            self.write('\x07')  # Ghostty bounces the dock icon and badges the tab

    def title(self, text):
        self.write(f'\x1b]2;{text}\x1b\\')

    def copy(self, text):
        self.write('\x1b]52;c;' + base64.b64encode(text.encode()).decode() + '\x1b\\')

    def point(self, shape):
        if GHOSTTY and shape != self.pointer:
            self.pointer = shape
            self.write(f'\x1b]22;{shape}\x1b\\')

    def clock(self):
        if not self.focused or CALM:
            return self.frozen_at
        return time.monotonic() - self.start - self.offset

    def place_images(self, images):
        """Kitty graphics: send each picture once, then place it under the text (z=-1) where the screen wants it."""
        wanted = [(i, y, x, c, r) for i, y, x, c, r, _ in images]
        if wanted == self.placed:
            return
        out = ['\x1b_Ga=d,d=a,q=2\x1b\\'] if self.placed else []
        for image_id, y, x, cols, rows, path in images:
            if image_id not in self.sent_images:
                try:
                    data = base64.b64encode(path.read_bytes()).decode()
                except OSError:
                    continue
                chunks = [data[k:k + 4096] for k in range(0, len(data), 4096)]
                for n, chunk in enumerate(chunks):
                    more = 1 if n < len(chunks) - 1 else 0
                    head = f'a=t,f=100,i={image_id},q=2,m={more}' if n == 0 else f'm={more},q=2'
                    out.append(f'\x1b_G{head};{chunk}\x1b\\')
                self.sent_images.add(image_id)
            out.append(f'\x1b7\x1b[{y + 1};{x + 1}H\x1b_Ga=p,i={image_id},c={cols},r={rows},C=1,z=-1,q=2\x1b\\\x1b8')
        self.placed = wanted
        self.write(''.join(out))

    def draw(self):
        w, h = shutil.get_terminal_size((100, 30))
        if (w, h) != self.size:
            self.size = (w, h)
            self.prev = []
            self.placed = []
            self.write('\x1b[2J')
        g = Grid(w, h)
        if w < 64 or h < 22:
            g.put(h//2, max(0, (w - 34)//2), 'Make the window a little bigger ♡', C.accent2, None, BOLD)
        else:
            now = self.clock()
            self.stack[-1].draw(g, now)
            wipe(g, now - self.changed)
            if self.helping:
                help_overlay(g, now)
        self.grid = g
        rows = [g.row(y) for y in range(h)]
        out = ['\x1b[?2026h']
        for y, row in enumerate(rows):
            if y >= len(self.prev) or self.prev[y] != row:
                out.append(f'\x1b[{y + 1};1H{row}')
        out.append('\x1b[0m\x1b[?2026l')
        self.prev = rows
        self.write(''.join(out))
        if IMAGES:
            self.place_images(g.images)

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
        if isinstance(k, tuple):
            self.mouse(screen, *k[1:])
            return
        if self.helping:
            self.helping = False
            return
        if as_command(k) == '?' and not screen.takes_text:
            self.helping = True
            return
        screen.key(k if screen.takes_text else as_command(k))

    def mouse(self, screen, button, x, y, pressed):
        token = self.grid.at(y, x) if self.grid else None
        if button in (64, 65):  # the wheel
            screen.key('up' if button == 64 else 'down')
            return
        if button & 32:  # motion
            screen.hover(token)
            self.point('pointer' if token else 'default')
            return
        if pressed and button == 0:
            if self.helping:
                self.helping = False
                return
            if token and token[0] == 'key' and token[1] == '?':
                self.helping = True
                return
            screen.click(token)

    def loop(self):
        import termios
        import tty
        fd = sys.stdin.fileno()
        saved = termios.tcgetattr(fd)
        signal.signal(signal.SIGWINCH, lambda *_: self.wake())
        signal.signal(signal.SIGTERM, lambda *_: self.quit())
        try:
            tty.setraw(fd)
            # Alternate screen, no cursor, focus reports, bracketed paste, grapheme widths, and the mouse.
            self.write('\x1b[?1049h\x1b[?25l\x1b[?1004h\x1b[?2004h\x1b[?2027h' +
                       ('\x1b[?1000h\x1b[?1003h\x1b[?1006h' if MOUSE else ''))
            self.title(C.name)
            self.push(Menu(self))
            self.store.refresh()
            last_refresh = time.monotonic()
            while self.running:
                for screen in list(self.stack):
                    screen.tick()
                self.draw()
                animating = self.focused and not CALM
                ready, _, _ = select.select([fd, self.pipe_r], [], [], 1/FPS if animating else 1.0)
                if self.pipe_r in ready:
                    try:
                        os.read(self.pipe_r, 4096)
                    except OSError:
                        pass
                if fd in ready:
                    data = os.read(fd, 65536).decode('utf-8', 'replace')
                    for k in parse_keys(data):
                        self.handle(k)
                        if not self.running:
                            break
                busy = self.store.active is not None
                if isinstance(self.stack[-1], Menu) and time.monotonic() - last_refresh > (15 if busy else 60):
                    last_refresh = time.monotonic()
                    self.store.refresh()
        finally:
            for screen in self.stack:
                job = getattr(screen, 'job', None)
                if isinstance(job, Job) and not isinstance(screen, Run):
                    job.stop()
            self.write('\x1b_Ga=d,d=A,q=2\x1b\\' if IMAGES else '')
            self.write('\x1b]9;4;0;0\x1b\\\x1b]22;default\x1b\\\x1b[0m\x1b[?1000l\x1b[?1003l\x1b[?1006l'
                       '\x1b[?2027l\x1b[?2004l\x1b[?1004l\x1b[?25h\x1b[?1049l')
            termios.tcsetattr(fd, termios.TCSADRAIN, saved)
        mark = '◀◀◀' if RECALL else '♥'
        print(mark + '  bye!' if NO_COLOR else sgr(C.accent2, C.bg, BOLD) + mark + '\x1b[0m  bye!')


def main():
    if sys.argv[1:2] == ['--fake-ship']:
        return fake_ship([a for a in sys.argv[2:] if a != '--recall'])
    if not sys.stdin.isatty() or not sys.stdout.isatty():
        print('scripts/bunni.py is a menu for a terminal window. Without one, use scripts/fork_ship.sh.')
        return 2
    App().loop()
    return 0


if __name__ == '__main__':
    sys.exit(main())

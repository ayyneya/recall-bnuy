#!/usr/bin/env python3
"""The release page Bunni's installed copies read (docs: updates-v2 spec 4.3, D.5, D.7).

build   fields JSON + Recall's notes -> the page text the release job publishes
parse   a page -> the fields (and Recall's notes, untouched)
edit    a page -> the same page with a new line, known issue or promote time (fork_ship.sh note/issue/--at)

Installed copies (1.6.7-bunni.4 and later, and Recall's own code before them) read three things from the page: the
first `<!-- minimum-macos: X -->` anywhere in it, and the bullets under the first heading that contains "What" and
"new" (or 更新内容 / 새로운 기능 for Chinese and Korean), up to the next line that starts with `#`. Everything this
file writes is shaped so that those readers find the fork's own lines and nothing of Recall's. `client_notes` is a
line-for-line port of that reader (app/Sources/UpdateService.swift, UpdateCheck.notes and plain).

Standard library only; run as python3 -I.
"""
import argparse
import json
import re
import sys
from pathlib import Path

LANGUAGES = ('en', 'zh', 'ko')
HEADINGS = {'en': "What's new", 'zh': '更新内容', 'ko': '새로운 기능'}
FORBIDDEN = set('@#*[]<>`')
KINDS = ('fix', 'small', 'big', 'recall')
INTRO = ("Bunni: Recall {base} with bunni's changes, including the full Discord card. Unsigned: the first time, "
         "open it from System Settings › Privacy & Security › Open Anyway.")
SUMMARY = "<summary>Recall's release notes</summary>"
VERSION = re.compile(r'[0-9A-Za-z][0-9A-Za-z.-]{0,63}')
ISO = re.compile(r'[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z')
# CharacterSet.newlines and .whitespaces, as Foundation defines them (the client splits and trims with these).
NEWLINES = re.compile('\r\n|[\n\x0b\x0c\r\x85  ]')
BLANKS = ' \t               　'


class PageError(ValueError):
    """A page or a field that would not read right on installed copies; the message is one plain sentence."""


# --- The installed client's reader (UpdateService.swift: notes, plain) -------------------------------------------

def plain(text):
    value = text.replace('**', '').replace('__', '').replace('`', '')
    while True:
        start = value.find('[')
        if start < 0:
            break
        middle = value.find('](', start + 1)
        if middle < 0:
            break
        end = value.find(')', middle + 2)
        if end < 0:
            break
        value = value[:start] + value[start + 1:middle] + value[end + 1:]
    return value


def lines(body):
    return NEWLINES.split(body)


def _under(body, heading):
    inside, items = False, []
    for raw in lines(body):
        line = raw.strip(BLANKS)
        if line.startswith('#'):
            if inside:
                break
            inside = heading(line)
            continue
        if not inside or not (line.startswith('- ') or line.startswith('* ')):
            continue
        items.append(plain(line[2:]))
    return items[:12]


def client_notes(body, language='en'):
    """The bullets an installed copy shows for `language` ('en', 'zh-Hans', 'ko', ...)."""
    heading = '更新内容' if language.startswith('zh') else '새로운 기능' if language.startswith('ko') else None
    if heading:
        items = _under(body, lambda line: heading in line)
        if items:
            return items
    return _under(body, lambda line: 'what' in line.lower() and 'new' in line.lower())


def client_minimum_macos(body):
    """UpdateCheck.minimumMacOS: the first such comment anywhere; 26.0 when there is none."""
    match = re.search(r'<!--\s*minimum-macos:\s*[0-9]+(\.[0-9]+){0,2}\s*-->', body)
    if not match:
        return '26.0'
    return re.search(r'[0-9]+(\.[0-9]+){0,2}', match.group(0)).group(0)


# --- Fields ----------------------------------------------------------------------------------------------------

def validate_line(text, *, minimum=8, maximum=120, what='The line'):
    """One line players read: trimmed, no line break, none of @ # * [ ] < > `, and for comments no '--'."""
    if not isinstance(text, str):
        raise PageError(f'{what} is missing.')
    value = text.strip()
    if NEWLINES.search(value):
        raise PageError(f'{what} must be one line.')
    bad = sorted(set(value) & FORBIDDEN)
    if bad:
        raise PageError(f'{what} cannot contain {" ".join(bad)}.')
    if '--' in value:
        raise PageError(f'{what} cannot contain two dashes in a row.')
    if not minimum <= len(value) <= maximum:
        raise PageError(f'{what} must be {minimum} to {maximum} characters (it is {len(value)}).')
    return value


def _bullets(value, what, minimum):
    """A language's lines: one string or a list of up to 12 strings."""
    items = [value] if isinstance(value, str) else list(value or [])
    if not items:
        raise PageError(f'{what} is missing.')
    if len(items) > 12:
        raise PageError(f'{what} has {len(items)} lines; installed copies show at most 12.')
    return [validate_line(item, minimum=minimum, what=what) for item in items]


def normalise(fields):
    """Checked copy of the fields with every language filled (missing Chinese or Korean use the English)."""
    out = dict(fields)
    if not isinstance(out.get('base'), str) or not re.fullmatch(r'[0-9]+(\.[0-9]+){1,3}', out['base']):
        raise PageError('The Recall base is not a version.')
    if out.get('kind') not in KINDS:
        raise PageError(f'The kind must be one of {", ".join(KINDS)}.')
    out['urgent'] = bool(out.get('urgent'))
    for key in ('quiet_since', 'urgent_below'):
        value = out.get(key)
        if value is not None and (not isinstance(value, str) or not VERSION.fullmatch(value)):
            raise PageError(f'{key} is not a version.')
    if out.get('quiet_since') is None:
        raise PageError('quiet_since is required.')
    minimum = out.get('minimum_macos')
    if not isinstance(minimum, str) or not re.fullmatch(r'[0-9]+(\.[0-9]+){0,2}', minimum):
        raise PageError('minimum_macos is not a macOS version.')
    note = out.get('note') or {}
    english = _bullets(note.get('en'), 'The English line', 8)
    out['note'] = {'en': english}
    for language in ('zh', 'ko'):
        out['note'][language] = _bullets(note[language], f'The {language} line', 2) if note.get(language) else english
    issue = out.get('known_issue')
    if issue:
        first = validate_line(issue.get('en'), minimum=2, maximum=140, what='The known issue')
        out['known_issue'] = {'en': first}
        for language in ('zh', 'ko'):
            text = issue.get(language)
            out['known_issue'][language] = validate_line(text, minimum=2, maximum=140, what='The known issue') if text else first
    else:
        out['known_issue'] = None
    heading = out.get('heading')
    if heading:
        first = validate_line(heading.get('en'), minimum=2, maximum=40, what='The heading')
        out['heading'] = {'en': first}
        for language in ('zh', 'ko'):
            text = heading.get(language)
            out['heading'][language] = validate_line(text, minimum=1, maximum=40, what='The heading') if text else first
    else:
        out['heading'] = None
    at = out['promote_at'] = out.get('promote_at')
    out['urgent_below'] = out.get('urgent_below')
    if at is not None and (not isinstance(at, str) or not ISO.fullmatch(at)):
        raise PageError('promote_at must look like 2026-12-05T17:00:00Z.')
    out['patches_off'] = bool(out.get('patches_off'))
    return out


# --- Recall's notes ---------------------------------------------------------------------------------------------

def bare(text):
    """Names lose their @, so the fork's page does not mention those people (as the old workflow did)."""
    return re.sub(r'(?<![\w`/.-])@(?=[A-Za-z0-9])', '', text)


def clean_recall(text):
    """Recall's own notes, made safe to sit under the fork's sections: no Verify block, no @mentions, and no HTML
    comment of any kind, so that a minimum-macos or update line of Recall's can never be read as the fork's."""
    text = re.sub(r'<details>\s*<summary>\s*Verify.*?</details>\s*', '', text, flags=re.S | re.I)
    text = re.sub(r'<!--.*?-->', '', text, flags=re.S)
    text = text.replace('<!--', '&lt;!--')
    return bare(text).strip()


# --- Build ------------------------------------------------------------------------------------------------------

def _update_line(f):
    parts = [f'kind={f["kind"]}', f'urgent={1 if f["urgent"] else 0}', f'quiet-since={f["quiet_since"]}']
    if f.get('urgent_below'):
        parts.append(f'urgent-below={f["urgent_below"]}')
    if f['patches_off']:
        parts.append('patches=off')
    return '<!-- update: ' + ' '.join(parts) + ' -->'


def build(fields, recall_notes=''):
    f = normalise(fields)
    comments = [f'<!-- minimum-macos: {f["minimum_macos"]} -->', _update_line(f)]
    if f['known_issue']:
        comments.append(f'<!-- known-issue: {f["known_issue"]["en"]} -->')
        comments.append(f'<!-- known-issue-zh: {f["known_issue"]["zh"]} -->')
        comments.append(f'<!-- known-issue-ko: {f["known_issue"]["ko"]} -->')
    if f['heading']:
        # Shown next to this release's date in the update history of later copies (spec D.2, D.3).
        comments.append(f'<!-- heading: {f["heading"]["en"]} -->')
        comments.append(f'<!-- heading-zh: {f["heading"]["zh"]} -->')
        comments.append(f'<!-- heading-ko: {f["heading"]["ko"]} -->')
    if f['promote_at']:
        comments.append(f'<!-- promote-at: {f["promote_at"]} -->')
    sections = []
    for language in LANGUAGES:
        sections.append(f'## {HEADINGS[language]}\n\n' + '\n'.join(f'- {line}' for line in f['note'][language]))
    recall = clean_recall(recall_notes or '')
    # The heading after the Korean section is required: installed copies end a section only at a line starting
    # with '#', and without it Korean players would read Recall's bullets too.
    page = (INTRO.format(base=f['base']) + '\n\n' + '\n'.join(comments) + '\n\n' + '\n\n'.join(sections) + '\n\n'
            + f'## From Recall {f["base"]}\n\n<details>\n{SUMMARY}\n\n' + (recall + '\n\n' if recall else '')
            + '</details>\n')
    check(page, f)
    return page


# --- Parse ------------------------------------------------------------------------------------------------------

def head_comments(body):
    """Comment lines before the first line that starts with '#' (where the v2 client and this file look)."""
    found = []
    for raw in lines(body):
        line = raw.strip(BLANKS)
        if line.startswith('#'):
            break
        found += re.findall(r'<!--(.*?)-->', line)
    return [c.strip() for c in found]


def _comment(comments, name):
    values = [c[len(name) + 1:].strip() for c in comments if c.startswith(name + ':')]
    return values


def update_fields(comments):
    """UpdateInfo.parse: the first update comment only; unknown keys ignored."""
    values = _comment(comments, 'update')
    if not values:
        return None
    out = {}
    for pair in values[0].split():
        key, _, value = pair.partition('=')
        out[key] = value
    return out


def _section(body, heading):
    """The fork's own bullets under a heading, read the way the installed reader reads them."""
    return _under(body, lambda line: line.lstrip('#').strip() == heading)


def parse(body):
    comments = head_comments(body)
    update = update_fields(comments)
    base = None
    match = re.search(r'^## From Recall (\S+)\s*$', body, flags=re.M)
    if match:
        base = match.group(1)
    recall = None
    start = body.find(SUMMARY)
    if start >= 0:
        rest = body[start + len(SUMMARY):]
        end = rest.rfind('</details>')
        recall = (rest[:end] if end >= 0 else rest).strip('\n')
    issue = None
    english_issue = _comment(comments, 'known-issue')
    if english_issue:
        issue = {'en': english_issue[0],
                 'zh': (_comment(comments, 'known-issue-zh') or english_issue)[0],
                 'ko': (_comment(comments, 'known-issue-ko') or english_issue)[0]}
    heading = None
    english_heading = _comment(comments, 'heading')
    if english_heading:
        heading = {'en': english_heading[0],
                   'zh': (_comment(comments, 'heading-zh') or english_heading)[0],
                   'ko': (_comment(comments, 'heading-ko') or english_heading)[0]}
    promote = _comment(comments, 'promote-at')
    minimum = _comment(comments, 'minimum-macos')
    return {
        'legacy': update is None,
        'kind': (update or {}).get('kind'),
        'urgent': (update or {}).get('urgent') == '1',
        'quiet_since': (update or {}).get('quiet-since'),
        'urgent_below': (update or {}).get('urgent-below'),
        'patches_off': (update or {}).get('patches') == 'off',
        'minimum_macos': minimum[0] if minimum else None,
        'base': base,
        # Only the fork's own part: Recall's notes below carry the same headings.
        'note': {language: _section(body[:match.start()] if match else body, HEADINGS[language]) for language in LANGUAGES},
        'known_issue': issue,
        'heading': heading,
        'promote_at': promote[0] if promote else None,
        'recall_notes': recall,
        'comments': comments,
    }


# --- Rules (also used by fork_doctor.py) ------------------------------------------------------------------------

def problems(body, expected=None):
    """What would read wrong on installed copies. `expected`: normalised fields to compare the lines against."""
    found = []
    comments = head_comments(body)
    page = parse(body)
    if page['legacy']:
        return found  # pages from before the new pipeline are reported by the doctor as warnings, not here
    for name in ('minimum-macos', 'update', 'known-issue', 'known-issue-zh', 'known-issue-ko', 'heading', 'heading-zh',
                 'heading-ko', 'promote-at'):
        if len(_comment(comments, name)) > 1:
            found.append(f'more than one {name} comment before the first heading')
    if len(re.findall(r'<!--\s*minimum-macos:', body)) != 1:
        found.append('the page must hold exactly one minimum-macos comment')
    if len(re.findall(r'<!--\s*update:', body)) != 1:
        found.append('the page must hold exactly one update comment')
    if page['minimum_macos'] is None or client_minimum_macos(body) != page['minimum_macos']:
        found.append("installed copies would not read the fork's minimum-macos line")
    if page['base'] is None:
        found.append('no "## From Recall <base>" heading after the Korean section')
    update = update_fields(comments) or {}
    if update.get('kind') not in KINDS:
        found.append(f'update comment has kind {update.get("kind")!r}')
    if update.get('urgent') not in ('0', '1'):
        found.append('update comment has no urgent=0 or urgent=1')
    if not VERSION.fullmatch(update.get('quiet-since') or ''):
        found.append('update comment has no quiet-since version')
    for language, client in (('en', 'en'), ('zh', 'zh-Hans'), ('ko', 'ko')):
        own = page['note'][language]
        shown = client_notes(body, client)
        if not own:
            found.append(f'no {HEADINGS[language]} section')
        elif shown != own:
            found.append(f'{client} copies would show {len(shown)} line(s), not the fork\'s {len(own)}')
        if expected and [plain(line) for line in expected['note'][language]] != shown:
            found.append(f'{client} copies would not show the planned line')
    issue = page['known_issue']
    if issue:
        for language, text in issue.items():
            try:
                validate_line(text, minimum=2, maximum=140, what='known issue')
            except PageError as error:
                found.append(f'{language} known issue: {error}')
    if page['heading']:
        for language, text in page['heading'].items():
            try:
                validate_line(text, minimum=1, maximum=40, what='heading')
            except PageError as error:
                found.append(f'{language} heading: {error}')
    if page['promote_at'] and not ISO.fullmatch(page['promote_at']):
        found.append('promote-at is not an ISO time')
    return found


def check(body, expected=None):
    found = problems(body, expected)
    if found:
        raise PageError('The page would not read right: ' + '; '.join(found) + '.')


# --- Edit -------------------------------------------------------------------------------------------------------

def edit(body, *, note=None, note_zh=None, note_ko=None, known_issue=None, known_issue_zh=None, known_issue_ko=None,
         clear_known_issue=False, promote_at=None, clear_promote_at=False, patches_off=None):
    """The same page with the given parts changed. Recall's section is kept as it is."""
    page = parse(body)
    if page['legacy']:
        return edit_legacy(body, note=note, note_zh=note_zh, note_ko=note_ko,
                           other=known_issue or clear_known_issue or promote_at or clear_promote_at or patches_off is not None)
    intro = re.match(r'Bunni: Recall (\S+) with', body)
    fields = {
        'base': page['base'] or (intro.group(1) if intro else None),
        'kind': page['kind'], 'urgent': page['urgent'], 'quiet_since': page['quiet_since'],
        'urgent_below': page['urgent_below'], 'minimum_macos': page['minimum_macos'],
        'patches_off': page['patches_off'] if patches_off is None else patches_off,
        'note': {key: value for key, value in page['note'].items()},
        'known_issue': None if clear_known_issue else page['known_issue'],
        'heading': page['heading'],
        'promote_at': None if clear_promote_at else page['promote_at'],
    }
    if note is not None:
        fields['note'] = {'en': note, 'zh': note_zh or note, 'ko': note_ko or note}
    else:
        if note_zh is not None:
            fields['note']['zh'] = note_zh
        if note_ko is not None:
            fields['note']['ko'] = note_ko
    if known_issue is not None:
        fields['known_issue'] = {'en': known_issue, 'zh': known_issue_zh, 'ko': known_issue_ko}
    if promote_at is not None:
        fields['promote_at'] = promote_at
    return _rebuild(fields, page['recall_notes'] or '')


def _rebuild(fields, recall_raw):
    """build(), except that Recall's section is put back byte for byte instead of being cleaned again."""
    marker = '\x00RECALL\x00'
    page = build(fields, 'placeholder')
    start = page.index(SUMMARY) + len(SUMMARY) + 2
    end = page.rindex('</details>')
    page = page[:start] + marker + page[end:]
    return page.replace(marker, recall_raw + '\n\n' if recall_raw else '')


def edit_legacy(body, *, note=None, note_zh=None, note_ko=None, other=False):
    """A page from before the new pipeline (1.6.7-bunni.6 and older): only its lines can change. The Chinese and
    Korean sections are put in before '## From Recall', where installed copies need them (Phase 0 of the spec)."""
    if other:
        raise PageError('This release was published before the new pipeline: only its lines can be changed here.')
    match = re.search(r'^## From Recall .*$', body, flags=re.M)
    if not match:
        raise PageError('This page has no "## From Recall" heading, so its sections cannot be placed safely.')
    head, tail = body[:match.start()], body[match.start():]
    current = {language: _section(head, HEADINGS[language]) for language in LANGUAGES}
    english = _bullets(note, 'The English line', 8) if note is not None else current['en']
    if not english:
        raise PageError('This page has no What\'s new section to change.')
    zh = _bullets(note_zh, 'The zh line', 2) if note_zh else (english if note is not None or not current['zh'] else current['zh'])
    ko = _bullets(note_ko, 'The ko line', 2) if note_ko else (english if note is not None or not current['ko'] else current['ko'])
    first = re.search(r'^##[^\n]*$', head, flags=re.M)
    intro = head[:first.start()] if first else head
    sections = [f'## {HEADINGS[language]}\n\n' + '\n'.join(f'- {line}' for line in lines_)
                for language, lines_ in (('en', english), ('zh', zh), ('ko', ko))]
    return intro.rstrip('\n') + '\n\n' + '\n\n'.join(sections) + '\n\n' + tail


# --- Command line -----------------------------------------------------------------------------------------------

def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    make = commands.add_parser('build')
    make.add_argument('--fields', type=Path, required=True)
    make.add_argument('--recall-notes', type=Path)
    make.add_argument('--output', type=Path, required=True)
    read = commands.add_parser('parse')
    read.add_argument('--body', type=Path, required=True)
    change = commands.add_parser('edit')
    change.add_argument('--body', type=Path, required=True)
    change.add_argument('--output', type=Path, required=True)
    change.add_argument('--note', action='append', help='a line players read; repeat for more than one')
    change.add_argument('--note-zh', action='append')
    change.add_argument('--note-ko', action='append')
    change.add_argument('--known-issue')
    change.add_argument('--known-issue-zh')
    change.add_argument('--known-issue-ko')
    change.add_argument('--clear-known-issue', action='store_true')
    change.add_argument('--promote-at')
    change.add_argument('--clear-promote-at', action='store_true')
    change.add_argument('--patches-off', dest='patches_off', action='store_const', const=True)
    change.add_argument('--patches-on', dest='patches_off', action='store_const', const=False)
    args = parser.parse_args(argv)
    try:
        if args.command == 'build':
            fields = json.loads(args.fields.read_text())
            recall = args.recall_notes.read_text() if args.recall_notes else ''
            args.output.write_text(build(fields, recall))
        elif args.command == 'parse':
            print(json.dumps(parse(args.body.read_text()), ensure_ascii=False, indent=1))
        else:
            if args.known_issue is not None and args.clear_known_issue:
                raise PageError('Choose either --known-issue or --clear-known-issue.')
            if args.promote_at is not None and args.clear_promote_at:
                raise PageError('Choose either --promote-at or --clear-promote-at.')
            page = edit(args.body.read_text(), note=args.note, note_zh=args.note_zh, note_ko=args.note_ko,
                        known_issue=args.known_issue, known_issue_zh=args.known_issue_zh,
                        known_issue_ko=args.known_issue_ko, clear_known_issue=args.clear_known_issue,
                        promote_at=args.promote_at, clear_promote_at=args.clear_promote_at,
                        patches_off=args.patches_off)
            args.output.write_text(page)
    except (PageError, OSError, json.JSONDecodeError) as error:
        print(f'fork_notes.py: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())

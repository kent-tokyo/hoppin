#!/usr/bin/env python3
"""Check the Markdown documentation.

  python3 scripts/check_docs.py

Fails when a relative link or heading anchor is broken, when a guide in docs/
is missing from the index (docs/README.md and docs/README.ja.md), or when a
guide has no counterpart in the other language.
"""
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Guides that are written in one language on purpose.
ONE_LANGUAGE = {'hop-differential.md', 'hop-injection-inventory.md', 'atomic-lookback.ja.md'}
LINK = re.compile(r'\]\(([^)\s]+)\)|(?:src|href|srcset)="([^"]+)"')


def slug(heading):
    heading = re.sub(r'\[([^\]]*)\]\([^)]*\)', r'\1', heading.strip()).replace('`', '').lower()
    return re.sub(r'[^\w\- ]', '', heading).replace(' ', '-')


def anchors(path):
    found, seen, fenced = set(), {}, False
    text = path.read_text(encoding='utf-8')
    for line in text.splitlines():
        if line.lstrip().startswith('```'):
            fenced = not fenced
        match = re.match(r'#+ (.*)', line)
        if match and not fenced:
            name = slug(match[1])
            count = seen.get(name, 0)
            seen[name] = count + 1
            found.add(f'{name}-{count}' if count else name)
    return found | set(re.findall(r'(?:id|name)="([^"]+)"', text))


def broken_links(root, files):
    for name in files:
        text = re.sub(r'```.*?```', '', (root / name).read_text(encoding='utf-8'), flags=re.S)
        text = re.sub(r'`[^`\n]*`', '``', text)
        for match in LINK.finditer(text):
            url = match[1] or match[2]
            if re.match(r'[a-z][a-z0-9+.-]*:', url):
                continue
            path, _, anchor = url.partition('#')
            target = Path(os.path.normpath((root / name).parent / path)) if path else root / name
            if not target.exists():
                yield f'{name}: broken link {url}'
            elif anchor and target.suffix == '.md' and anchor not in anchors(target):
                yield f'{name}: missing heading {url}'


def index_problems(root):
    docs = root / 'docs'
    guides = sorted(p.name for p in docs.glob('*.md') if not p.name.startswith('README'))
    stems = sorted({n.removesuffix('.md').removesuffix('.ja') for n in guides})
    for index, japanese in (('README.md', False), ('README.ja.md', True)):
        listed = set(re.findall(r'\]\(([\w.-]+?)(?:\.ja)?\.md', (docs / index).read_text(encoding='utf-8')))
        for stem in stems:
            if stem not in listed:
                yield f'docs/{index}: {stem} is not listed'
    for name in guides:
        if name in ONE_LANGUAGE:
            continue
        other = name.removesuffix('.ja.md') + '.md' if name.endswith('.ja.md') else name.removesuffix('.md') + '.ja.md'
        if other not in guides:
            yield f'docs/{name}: no docs/{other}'


def count_problems(root):
    """The number of compared pipelines that docs/hop-differential.md states."""
    doc, folder = root / 'docs' / 'hop-differential.md', root / 'fixtures' / 'hop' / 'parity'
    if not folder.is_dir():
        return
    found = len(list(folder.glob('*.hpl')))
    stated = re.search(r'<!-- parity-pipelines -->([\d,]+)<!--', doc.read_text(encoding='utf-8'))
    if not stated or int(stated[1].replace(',', '')) != found:
        yield f'docs/hop-differential.md: state {found:,} between the parity-pipelines marks'


def rate_problems(root):
    """The Hop import rate reads the same wherever it is shown."""
    names = ['README.md', 'README_ja.md', 'README_zh-Hans.md', 'docs/hop-compat-report.md', 'docs/hop-compat-report.ja.md']
    shown = {}
    for name in names:
        path = root / name
        if not path.is_file():
            return
        found = re.search(r'<!-- hop-import-rate -->(.*?)<!--', path.read_text(encoding='utf-8'))
        shown[name] = found[1] if found else None
    if len(set(shown.values())) != 1 or None in shown.values():
        yield 'the Hop import rate differs: ' + ', '.join(f'{n}: {v}' for n, v in shown.items())


def problems(root, files):
    return [*broken_links(root, files), *index_problems(root), *count_problems(root), *rate_problems(root)]


def main():
    listed = subprocess.run(['git', 'ls-files', '--cached', '--others', '--exclude-standard', '*.md'],
                            cwd=ROOT, check=True, capture_output=True, text=True).stdout.split()
    found = problems(ROOT, [f for f in listed if (ROOT / f).exists()])
    print('\n'.join(found) or 'Documentation checks passed.')
    sys.exit(1 if found else 0)


if __name__ == '__main__':
    main()

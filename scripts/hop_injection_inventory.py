#!/usr/bin/env python3
"""Inventory Hop Metadata Injection mappings in a local, pinned corpus.

This is a static inventory, not an implementation or an importability test.
Only PROJECT_HOME and the current pipeline directory are resolved; other
variables, paths outside the corpus, and missing targets remain unresolved.
"""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import xml.etree.ElementTree as ET

VARIABLE = re.compile(r"\$\{[^}]*\}")


def project_home(source, root):
    for directory in (source.parent, *source.parent.parents):
        if not directory.is_relative_to(root):
            break
        if (directory / 'project-config.json').is_file():
            return directory
    return None


def resolve_target(source, reference, root):
    if not reference:
        return None, 'empty target'
    home = project_home(source, root)
    if '${PROJECT_HOME}' in reference:
        if home is None:
            return None, 'project home not found'
        reference = reference.replace('${PROJECT_HOME}', str(home))
    reference = reference.replace('${Internal.Pipeline.Filename.Directory}', str(source.parent))
    if VARIABLE.search(reference):
        return None, 'unresolved variable'
    if '://' in reference:
        return None, 'non-local target'
    path = Path(reference)
    if not path.is_absolute():
        path = source.parent / path
    path = path.resolve()
    if not path.is_relative_to(root):
        return None, 'target outside corpus'
    if not path.is_file():
        return None, 'target missing'
    return path, None


def transform_index(content):
    tree = ET.fromstring(content)
    index = {}
    for node in tree.findall('./transform'):
        name = node.findtext('name', '')
        index.setdefault(name, []).append(node.findtext('type', ''))
    return index


def inventory(root):
    root = root.resolve(strict=True)
    if not root.is_dir():
        raise ValueError('corpus must be a directory')
    files = []
    errors = []
    counts = Counter()
    for source in sorted(root.rglob('*.hpl')):
        resolved = source.resolve()
        if not resolved.is_relative_to(root):
            errors.append({'path': source.relative_to(root).as_posix(), 'error': 'file outside corpus'})
            continue
        try:
            content = source.read_bytes()
            document = ET.fromstring(content)
        except (OSError, ET.ParseError) as error:
            errors.append({'path': source.relative_to(root).as_posix(), 'error': str(error)})
            continue
        for node in document.findall('./transform'):
            if node.findtext('type') != 'MetaInject':
                continue
            reference = node.findtext('filename', '').strip()
            target, problem = resolve_target(source, reference, root)
            target_index = {}
            target_hash = None
            if target:
                try:
                    target_content = target.read_bytes()
                    target_hash = hashlib.sha256(target_content).hexdigest()
                    target_index = transform_index(target_content)
                except (OSError, ET.ParseError) as error:
                    problem = f'target unreadable: {error}'
            mappings = []
            for m in node.findall('./mappings/mapping'):
                target_name = m.findtext('target_transform_name', '')
                types = target_index.get(target_name, [])
                target_type = types[0] if len(types) == 1 else None
                issue = None if len(types) == 1 else ('target transform missing' if not types else 'duplicate target transform')
                item = {'target_transform': target_name, 'target_type': target_type,
                        'attribute': m.findtext('target_attribute_key', ''),
                        'detail': m.findtext('target_detail', ''),
                        'source_transform': m.findtext('source_transform', ''),
                        'source_field': m.findtext('source_field', ''), 'issue': issue}
                mappings.append(item)
                counts[(target_type or '<unresolved>', item['attribute'], item['detail'])] += 1
            files.append({'path': source.relative_to(root).as_posix(),
                          'sha256': hashlib.sha256(content).hexdigest(),
                          'transform': node.findtext('name', ''), 'target_reference': reference,
                          'target_path': target.relative_to(root).as_posix() if target else None,
                          'target_sha256': target_hash, 'target_error': problem, 'mappings': mappings})
    return {'scope': 'Static mapping inventory; counts do not imply support or execution equivalence.',
            'injections': files, 'errors': errors,
            'attributes': [{'target_type': kind, 'attribute': key, 'detail': detail, 'mappings': count}
                           for (kind, key, detail), count in sorted(counts.items(), key=lambda x: (-x[1], x[0]))]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('corpus', type=Path)
    parser.add_argument('--output', required=True, type=Path)
    args = parser.parse_args()
    args.output.write_text(json.dumps(inventory(args.corpus), ensure_ascii=False, indent=2) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()

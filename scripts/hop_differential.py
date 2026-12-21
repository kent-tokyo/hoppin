#!/usr/bin/env python3
"""Run pinned Hop and Hoppin cases independently and compare explicit outputs.

The manifest and commands are trusted local inputs. Each side receives its own
copy of the fixture directory and a minimal, deterministic environment. This
runner reports unexecuted cases separately and does not infer Hop compatibility
from static importability. CSV and JSONL comparison is exact; it does not infer
SQL types or supply tolerances. Configure DB services and exports explicitly.
"""
import argparse
from collections import Counter
import csv
from decimal import Decimal
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile

MAX_OUTPUT_BYTES = 64 * 1024 * 1024


def local_path(root, relative, *, exists=True):
    root = root.resolve(strict=True)
    if not isinstance(relative, str) or not relative or Path(relative).is_absolute() or '..' in Path(relative).parts:
        raise ValueError('path must be a nonempty relative path without ..')
    candidate = (root / relative).resolve(strict=exists)
    if not candidate.is_relative_to(root):
        raise ValueError('path escapes its root')
    return candidate


def reject_links(root):
    for directory, dirs, files in os.walk(root, followlinks=False):
        for name in dirs + files:
            if (Path(directory) / name).is_symlink():
                raise ValueError('fixture symlinks are not supported')


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f'duplicate JSON key: {key}')
        result[key] = value
    return result


def typed(value):
    if value is None:
        return ['null']
    if isinstance(value, bool):
        return ['bool', value]
    if isinstance(value, int):
        return ['int', str(value)]
    if isinstance(value, Decimal):
        if not value.is_finite():
            raise ValueError('non-finite JSON number')
        sign, digits, exponent = value.as_tuple()
        digits = list(digits)
        if not any(digits):
            return ['decimal', '0']
        while digits[-1] == 0:
            digits.pop()
            exponent += 1
        return ['decimal', sign, ''.join(map(str, digits)), exponent]
    if isinstance(value, str):
        return ['string', value]
    if isinstance(value, list):
        return ['array', [typed(item) for item in value]]
    if isinstance(value, dict):
        return ['object', [[key, typed(value[key])] for key in sorted(value)]]
    raise ValueError('unsupported JSON value')


def records(path, kind):
    if path.stat().st_size > MAX_OUTPUT_BYTES:
        raise ValueError('output exceeds comparison limit')
    with path.open(encoding='utf-8', newline='') as stream:
        if kind == 'csv':
            for row in csv.reader(stream, strict=True):
                yield json.dumps(row, ensure_ascii=False, separators=(',', ':'))
        elif kind == 'jsonl':
            for line in stream:
                if not line.strip():
                    raise ValueError('blank JSONL record')
                item = json.loads(line, parse_float=Decimal, object_pairs_hook=unique_object,
                                  parse_constant=lambda value: (_ for _ in ()).throw(ValueError(f'invalid JSON number: {value}')))
                yield json.dumps(typed(item), ensure_ascii=False, separators=(',', ':'))
        else:
            raise ValueError(f'unsupported output format: {kind}')


def compare_files(left, right, kind, ordered, expected_records=None):
    a, b = records(left, kind), records(right, kind)
    if ordered:
        from itertools import zip_longest
        sentinel = object()
        number = 0
        for number, (x, y) in enumerate(zip_longest(a, b, fillvalue=sentinel), 1):
            if x != y:
                return f'record {number} differs or is missing'
        if expected_records is not None and number != expected_records:
            return f'record count {number}, expected {expected_records}'
        return None
    left_counts, right_counts = Counter(a), Counter(b)
    if left_counts != right_counts:
        return 'unordered records or duplicate counts differ'
    if expected_records is not None and sum(left_counts.values()) != expected_records:
        return f'record count {sum(left_counts.values())}, expected {expected_records}'
    return None


def run_process(argv, cwd, env, timeout):
    if not argv or not all(isinstance(arg, str) for arg in argv):
        raise ValueError('command must be a nonempty array of strings')
    with tempfile.TemporaryFile() as log:
        try:
            process = subprocess.Popen(argv, cwd=cwd, env=env, stdout=log, stderr=subprocess.STDOUT,
                                       start_new_session=(os.name == 'posix'))
        except OSError as error:
            return {'status': 'not_run', 'error': str(error)}
        try:
            code = process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                if os.name == 'posix':
                    os.killpg(process.pid, signal.SIGKILL)
                else:
                    process.kill()
            except ProcessLookupError:
                pass
            process.wait()
            return {'status': 'not_run', 'error': 'command timed out'}
        log.seek(0, os.SEEK_END)
        log.seek(max(0, log.tell() - 8192))
        return {'status': 'executed', 'exit_code': code, 'log_tail': log.read().decode('utf-8', errors='replace')}


def run_case(case, fixture_root, hop, hoppin, work_root, java_home=None, artifact_root=None):
    fixture = local_path(fixture_root, case['fixture'])
    if not fixture.is_dir():
        raise ValueError('fixture is not a directory')
    reject_links(fixture)
    outputs = case['outputs']
    if not isinstance(outputs, list) or not outputs:
        raise ValueError('at least one explicit output is required')
    if len({o['path'] for o in outputs}) != len(outputs):
        raise ValueError('duplicate output path')
    for spec in outputs:
        if not isinstance(spec, dict) or spec.get('presence', 'present') not in ('present', 'absent'):
            raise ValueError('invalid output specification')
        path = local_path(fixture, spec['path'], exists=False)
        if path.exists():
            raise ValueError('fixture must not contain a declared output')
        if spec.get('presence', 'present') == 'present' and (spec.get('format') not in ('csv', 'jsonl') or not isinstance(spec.get('ordered'), bool)):
            raise ValueError('present output requires a supported format and boolean ordered')
        count = spec.get('expected_records')
        if count is not None and (not isinstance(count, int) or isinstance(count, bool) or count < 0):
            raise ValueError('expected_records must be a nonnegative integer')
    extra = case.get('environment', {})
    if not isinstance(extra, dict) or not all(isinstance(k, str) and isinstance(v, str) for k, v in extra.items()):
        raise ValueError('environment must be a string map')
    if set(extra) & {'PATH', 'HOME', 'TMPDIR', 'LANG', 'LC_ALL', 'TZ'}:
        raise ValueError('environment cannot override isolation settings')
    for name in ('hop', 'hoppin'):
        if not isinstance(case[name], list) or not case[name] or not all(isinstance(arg, str) for arg in case[name]):
            raise ValueError('command must be a nonempty array of strings')
    timeout = case.get('timeout_seconds', 60)
    if not isinstance(timeout, int) or isinstance(timeout, bool) or not 1 <= timeout <= 3600:
        raise ValueError('timeout must be an integer from 1 to 3600 seconds')
    expected = case['expected_exit']
    if not isinstance(expected, int) or isinstance(expected, bool) or expected < 0:
        raise ValueError('expected_exit must be an integer')
    sides = {}
    for name, executable in [('hop', hop), ('hoppin', hoppin)]:
        side = work_root / name
        side.mkdir()
        case_dir = side / 'case'
        shutil.copytree(fixture, case_dir)
        home = side / 'home'; home.mkdir()
        temp = side / 'tmp'; temp.mkdir()
        env = {'PATH': os.environ.get('PATH', ''), 'HOME': str(home), 'TMPDIR': str(temp),
               'LANG': 'C', 'LC_ALL': 'C', 'TZ': 'UTC'}
        if java_home is not None:
            env['JAVA_HOME'] = str(java_home)
        env.update({key: value.replace('{case}', str(case_dir)).replace('{side}', name) for key, value in extra.items()})
        argv = [arg.replace('{runner}', str(executable)).replace('{case}', str(case_dir))
                for arg in case[name]]
        sides[name] = {'root': case_dir, 'run': run_process(argv, case_dir, env, timeout)}
    result = {'id': case['id'], 'status': 'not_run', 'runs': {k: v['run'] for k, v in sides.items()}, 'differences': []}
    if any(side['run']['status'] != 'executed' for side in sides.values()):
        return result
    for name, side in sides.items():
        if side['run']['exit_code'] != expected:
            result['differences'].append(f'{name} exit code {side["run"]["exit_code"]}, expected {expected}')
    for spec in outputs:
        presence = spec.get('presence', 'present')
        if presence not in ('present', 'absent'):
            raise ValueError('presence must be present or absent')
        paths = {name: local_path(side['root'], spec['path'], exists=False) for name, side in sides.items()}
        if presence == 'absent':
            if any(path.exists() for path in paths.values()):
                result['differences'].append(f'{spec["path"]}: expected absent')
            continue
        if not all(path.is_file() for path in paths.values()):
            result['differences'].append(f'{spec["path"]}: missing or not a file')
            continue
        kind = spec['format']
        ordered = spec['ordered']
        if not isinstance(ordered, bool):
            raise ValueError('ordered must be boolean')
        try:
            difference = compare_files(paths['hop'], paths['hoppin'], kind, ordered, spec.get('expected_records'))
        except (UnicodeError, ValueError, csv.Error) as error:
            difference = f'invalid or unsupported output: {error}'
        if difference:
            result['differences'].append(f'{spec["path"]}: {difference}')
    result['status'] = 'failed' if result['differences'] else 'matched'
    if result['status'] == 'failed' and artifact_root is not None:
        try:
            artifact_root.mkdir(parents=True, exist_ok=False)
            shutil.copytree(fixture, artifact_root / 'input')
            for name, side in sides.items():
                for spec in outputs:
                    path = local_path(side['root'], spec['path'], exists=False)
                    if path.is_file():
                        if path.stat().st_size > MAX_OUTPUT_BYTES:
                            raise ValueError('output exceeds artifact limit')
                        destination = artifact_root / name / spec['path']
                        destination.parent.mkdir(parents=True, exist_ok=True)
                        shutil.copy2(path, destination)
            result['artifacts'] = str(artifact_root)
        except (OSError, ValueError) as error:
            result['artifact_error'] = str(error)
    return result


def run_manifest(manifest, fixture_root, hop, hoppin, java_home=None, artifact_root=None):
    ids = [case['id'] for case in manifest['cases']]
    if not ids or not all(isinstance(item, str) and item for item in ids) or len(ids) != len(set(ids)):
        raise ValueError('case ids must be nonempty and unique')
    results = []
    with tempfile.TemporaryDirectory(prefix='hoppin-hop-diff-') as temp:
        for number, case in enumerate(manifest['cases']):
            work = Path(temp) / str(number); work.mkdir()
            try:
                results.append(run_case(case, fixture_root, hop, hoppin, work, java_home, artifact_root / str(number) if artifact_root is not None else None))
            except (OSError, ValueError, KeyError, TypeError, csv.Error, json.JSONDecodeError) as error:
                results.append({'id': case['id'], 'status': 'not_run', 'error': str(error)})
    return {'scope': 'explicit case outputs only; not an overall compatibility rate', 'results': results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--manifest', type=Path, required=True)
    parser.add_argument('--fixtures', type=Path, required=True)
    parser.add_argument('--hop', type=Path, required=True)
    parser.add_argument('--hoppin', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--java-home', type=Path)
    parser.add_argument('--artifacts', type=Path, help='new directory for failed-case inputs and outputs')
    args = parser.parse_args()
    manifest = json.loads(args.manifest.read_text(encoding='utf-8'))
    if args.artifacts is not None:
        args.artifacts.mkdir(parents=True, exist_ok=False)
    result = run_manifest(manifest, args.fixtures.resolve(strict=True), args.hop.resolve(strict=True), args.hoppin.resolve(strict=True), args.java_home.resolve(strict=True) if args.java_home else None, args.artifacts.resolve() if args.artifacts else None)
    args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    return 0 if all(case['status'] == 'matched' for case in result['results']) else 1


if __name__ == '__main__':
    raise SystemExit(main())

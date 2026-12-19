import csv
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name('generate_merge_fixture.py')


def rows(path):
    with path.open(encoding='utf-8', newline='') as f:
        return list(csv.DictReader(f))


class MergeFixtureTest(unittest.TestCase):
    def test_reference_states_and_deterministic_hashes(self):
        with tempfile.TemporaryDirectory() as scratch:
            first = Path(scratch) / 'first'
            second = Path(scratch) / 'second'
            for output in (first, second):
                subprocess.run([sys.executable, str(SCRIPT), str(output)], check=True)
            manifest = json.loads((first / 'manifest.json').read_text())
            self.assertEqual((first / 'manifest.json').read_bytes(), (second / 'manifest.json').read_bytes())
            for entry in manifest['files']:
                data = (first / entry['path']).read_bytes()
                self.assertEqual(data, (second / entry['path']).read_bytes())
                self.assertEqual(hashlib.sha256(data).hexdigest(), entry['sha256'])
                self.assertEqual(len(rows(first / entry['path'])), entry['rows'])
            initial = {r['ID']: r for r in rows(first / 'initial.csv')}
            for row in rows(first / 'on_time.csv'):
                initial[row['ID']] = row
            self.assertEqual(list(initial.values()), rows(first / 'expected_after_on_time.csv'))
            late = rows(first / 'late.csv')[0]
            self.assertLess(late['EVENT_TIME'], manifest['scenarios'][0]['expected_checkpoint'])
            self.assertGreater(late['EVENT_TIME'], initial[late['ID']]['EVENT_TIME'])
            initial[late['ID']] = late
            self.assertEqual(list(initial.values()), rows(first / 'expected_final.csv'))
            self.assertEqual(initial['A']['AMOUNT'], r'\N')
            self.assertEqual(initial['B']['REGION'], '大阪')
            duplicate = rows(first / 'duplicate_key.csv')
            self.assertLess(len({row['ID'] for row in duplicate}), len(duplicate))
            self.assertIn(r'\N', [row['ID'] for row in rows(first / 'null_key.csv')])
            for scenario in manifest['scenarios'][1:]:
                self.assertEqual(scenario['expected'], 'expected_final.csv')
                self.assertEqual(scenario['expected_checkpoint'], '2026-12-01T12:00:00Z')
            self.assertEqual([s['outcome'] for s in manifest['scenarios']],
                             ['commit', 'commit', 'commit_no_change', 'reject', 'reject'])

    def test_reference_contract_with_transactional_local_model(self):
        import sqlite3

        with tempfile.TemporaryDirectory() as scratch:
            out = Path(scratch) / 'fixture'
            subprocess.run([sys.executable, str(SCRIPT), str(out)], check=True)
            db = sqlite3.connect(':memory:')
            db.execute('CREATE TABLE records (id TEXT PRIMARY KEY, event_time TEXT NOT NULL, amount TEXT, region TEXT)')
            db.execute('CREATE TABLE checkpoint (value TEXT NOT NULL)')
            def values(name):
                return [(r['ID'], r['EVENT_TIME'], None if r['AMOUNT'] == r'\N' else r['AMOUNT'], r['REGION'])
                        for r in rows(out / name)]
            db.executemany('INSERT INTO records VALUES (?, ?, ?, ?)', values('initial.csv'))
            db.execute('INSERT INTO checkpoint VALUES (?)', ('2026-12-01T09:00:00Z',))
            db.commit()

            def apply(name):
                batch = values(name)
                ids = [row[0] for row in batch]
                if r'\N' in ids or len(ids) != len(set(ids)):
                    return False
                with db:
                    db.executemany('INSERT INTO records VALUES (?, ?, ?, ?) ON CONFLICT(id) '
                                   'DO UPDATE SET event_time=excluded.event_time, amount=excluded.amount, region=excluded.region '
                                   'WHERE excluded.event_time > records.event_time', batch)
                    db.execute('UPDATE checkpoint SET value = max(value, ?)', (max(row[1] for row in batch),))
                return True

            def snapshot(expected):
                self.assertEqual(db.execute('SELECT * FROM records ORDER BY id').fetchall(), values(expected))
                self.assertEqual(db.execute('SELECT value FROM checkpoint').fetchone()[0], '2026-12-01T12:00:00Z')

            self.assertTrue(apply('on_time.csv'))
            snapshot('expected_after_on_time.csv')
            self.assertTrue(apply('late.csv'))
            snapshot('expected_final.csv')
            self.assertTrue(apply('late.csv'))
            snapshot('expected_final.csv')
            for invalid in ('duplicate_key.csv', 'null_key.csv'):
                self.assertFalse(apply(invalid))
                snapshot('expected_final.csv')
            db.close()

    def test_refuses_existing_destination(self):
        with tempfile.TemporaryDirectory() as scratch:
            out = Path(scratch) / 'fixture'
            out.mkdir()
            sentinel = out / 'keep'
            sentinel.write_text('existing')
            run = subprocess.run([sys.executable, str(SCRIPT), str(out)], capture_output=True)
            self.assertNotEqual(run.returncode, 0)
            self.assertEqual(sentinel.read_text(), 'existing')
            self.assertEqual(sorted(p.name for p in out.iterdir()), ['keep'])


if __name__ == '__main__':
    unittest.main()

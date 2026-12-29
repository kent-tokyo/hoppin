import importlib.util
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / 'check_docs.py'
spec = importlib.util.spec_from_file_location('check_docs', SCRIPT)
check_docs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check_docs)


class CheckDocsTest(unittest.TestCase):
    def tree(self, temp, files):
        root = Path(temp)
        for name, text in files.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_text(text, encoding='utf-8')
        return check_docs.problems(root, list(files))

    def test_a_consistent_tree_passes(self):
        with tempfile.TemporaryDirectory() as temp:
            self.assertEqual(self.tree(temp, {
                'docs/README.md': '[a](a.md#two-words)\n', 'docs/README.ja.md': '[a](a.ja.md)\n',
                'docs/a.md': '# A\n## Two words\n`[not](a-link.md)`\n', 'docs/a.ja.md': '# A\n'}), [])

    def test_problems_are_reported(self):
        with tempfile.TemporaryDirectory() as temp:
            found = self.tree(temp, {
                'docs/README.md': '[a](a.md#nowhere) [c](c.md)\n', 'docs/README.ja.md': '\n',
                'docs/a.md': '# A\n'})
            self.assertEqual(found, [
                'docs/README.md: missing heading a.md#nowhere', 'docs/README.md: broken link c.md',
                'docs/README.ja.md: a is not listed', 'docs/a.md: no docs/a.ja.md'])

    def test_a_stale_count_is_reported(self):
        with tempfile.TemporaryDirectory() as temp:
            found = self.tree(temp, {
                'docs/README.md': '[h](hop-differential.md)\n', 'docs/README.ja.md': '[h](hop-differential.md)\n',
                'docs/hop-differential.md': '<!-- parity-pipelines -->5<!-- /parity-pipelines -->\n',
                'fixtures/hop/parity/a.hpl': ''})
            self.assertEqual(found, [
                'docs/hop-differential.md: state 1 between the parity-pipelines marks'])


if __name__ == '__main__':
    unittest.main()

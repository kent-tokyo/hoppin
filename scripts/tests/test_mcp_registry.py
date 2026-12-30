import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SERVER = json.loads((ROOT / 'server.json').read_text(encoding='utf-8'))


class McpRegistry(unittest.TestCase):
    def test_the_crate_readme_proves_ownership(self):
        # The registry looks for this text on crates.io, which drops HTML comments.
        readme = (ROOT / 'crates/hoppin-cli/README.md').read_text(encoding='utf-8')
        self.assertIn(f"`mcp-name: {SERVER['name']}`", readme)

    def test_registry_limits(self):
        self.assertLessEqual(len(SERVER['description']), 100)
        self.assertEqual([p['identifier'] for p in SERVER['packages']], ['hoppin'])


if __name__ == '__main__':
    unittest.main()

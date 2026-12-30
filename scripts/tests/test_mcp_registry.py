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

    def test_the_bundle_settings_fit_together(self):
        manifest = json.loads((ROOT / 'packaging/mcpb/manifest.json').read_text(encoding='utf-8'))
        config = manifest['server']['mcp_config']
        text = json.dumps(config)
        for key, option in manifest['user_config'].items():
            self.assertIn('${user_config.' + key + '}', text)
            # Clients leave the placeholder in place when an option has no value.
            self.assertTrue(option['required'] or option['default'] == '', key)
        self.assertNotIn('--allow-execute', config['args'])


if __name__ == '__main__':
    unittest.main()

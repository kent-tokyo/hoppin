import importlib.util
from pathlib import Path
import tempfile
import unittest

MODULE_PATH = Path(__file__).resolve().parents[1] / 'hop_injection_inventory.py'
SPEC = importlib.util.spec_from_file_location('hop_injection_inventory', MODULE_PATH)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class InjectionInventoryTests(unittest.TestCase):
    def test_resolves_project_and_records_detail_and_types(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project = root / 'project'
            project.mkdir()
            (project / 'project-config.json').write_text('{}')
            (project / 'child.hpl').write_text('<pipeline><transform><name>select</name><type>SelectValues</type></transform></pipeline>')
            (project / 'parent.hpl').write_text('''<pipeline><transform><name>inject</name><type>MetaInject</type>
              <filename>${PROJECT_HOME}/child.hpl</filename><mappings><mapping>
              <target_transform_name>select</target_transform_name><target_attribute_key>FIELD_NAME</target_attribute_key>
              <target_detail>Y</target_detail><source_transform>metadata</source_transform><source_field>name</source_field>
              </mapping></mappings></transform></pipeline>''')
            result = MODULE.inventory(root)
            self.assertEqual(len(result['injections']), 1)
            entry = result['injections'][0]
            self.assertEqual(entry['target_path'], 'project/child.hpl')
            self.assertIsNone(entry['target_error'])
            self.assertEqual(entry['mappings'][0]['target_type'], 'SelectValues')
            self.assertEqual(entry['mappings'][0]['detail'], 'Y')
            self.assertEqual(result['attributes'][0]['mappings'], 1)
            self.assertEqual(len(entry['sha256']), 64)

    def test_unresolved_paths_and_unreadable_inputs_are_not_success(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'broken.hpl').write_text('<pipeline>')
            (root / 'parent.hpl').write_text('''<pipeline>
              <transform><name>dynamic</name><type>MetaInject</type><filename>${OTHER}/child.hpl</filename></transform>
              <transform><name>outside</name><type>MetaInject</type><filename>../outside.hpl</filename></transform>
              <transform><name>missing</name><type>MetaInject</type><filename>missing.hpl</filename></transform>
              </pipeline>''')
            result = MODULE.inventory(root)
            self.assertEqual(len(result['errors']), 1)
            self.assertEqual([x['target_error'] for x in result['injections']],
                             ['unresolved variable', 'target outside corpus', 'target missing'])

    def test_duplicate_target_names_are_ambiguous(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'child.hpl').write_text('<pipeline><transform><name>x</name><type>A</type></transform><transform><name>x</name><type>B</type></transform></pipeline>')
            (root / 'parent.hpl').write_text('''<pipeline><transform><type>MetaInject</type><filename>child.hpl</filename>
              <mappings><mapping><target_transform_name>x</target_transform_name><target_attribute_key>name</target_attribute_key></mapping></mappings>
              </transform></pipeline>''')
            item = MODULE.inventory(root)['injections'][0]['mappings'][0]
            self.assertIsNone(item['target_type'])
            self.assertEqual(item['issue'], 'duplicate target transform')


if __name__ == '__main__':
    unittest.main()

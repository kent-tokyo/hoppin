import importlib.util
from pathlib import Path
import pytest

path = Path(__file__).resolve().parents[1] / 'hop_output_summary.py'
spec = importlib.util.spec_from_file_location('hop_output_summary', path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def test_unrun_files_are_in_denominator_and_duplicates_rejected():
    inventory = {'cases': [{'path': p, 'pipeline_imported': True} for p in ['a', 'b', 'c']]}
    report = {'results': [{'path': 'a', 'status': 'matched'}, {'path': 'b', 'status': 'failed'},
                          {'path': 'c', 'status': 'not_run'}]}
    result = module.summarize(report, inventory)
    assert result['matched_all_rate'] == 1 / 3
    assert result['matched_executed_rate'] == 1 / 2
    assert result['executed_all_rate'] == 2 / 3
    report['results'][2]['path'] = 'a'
    with pytest.raises(ValueError):
        module.summarize(report, inventory)

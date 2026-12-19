import copy
import pytest
from compare_talend import METRICS, WORKFLOWS, evaluate


def data():
    def rows(n):
        return [{'name': name, 'metric': METRICS[name], 'samples': [n] * 10,
                 'correct': True, 'credits': 1} for name in sorted(WORKFLOWS)]
    return {'hoppin': rows(8), 'talend': rows(10)}


def test_requires_correct_results_and_comparable_measurements():
    example = data()
    assert evaluate(example)['provisional_pass']
    bad = copy.deepcopy(example)
    bad['hoppin'][0]['correct'] = False
    with pytest.raises(ValueError):
        evaluate(bad)
    bad = copy.deepcopy(example)
    target = next(row for row in bad['talend'] if row['name'] == 'csv_bulk')
    target['samples'] = [10] * 9
    with pytest.raises(ValueError):
        evaluate(bad)
    bad = copy.deepcopy(example)
    bad['talend'][0]['metric'] = 'unexpected'
    with pytest.raises(ValueError):
        evaluate(bad)
    bad = copy.deepcopy(example)
    for product in ('hoppin', 'talend'):
        next(row for row in bad[product] if row['name'] == 'join_aggregate')['metric'] = 'seconds'
    with pytest.raises(ValueError):
        evaluate(bad)


def test_worse_cost_or_time_blocks_pass():
    example = data()
    example['hoppin'][0]['credits'] = 2
    assert not evaluate(example)['provisional_pass']
    example = data()
    example['hoppin'][0]['samples'] = [12] * 10
    assert not evaluate(example)['provisional_pass']

"""Standard-library checks for source isolation, logged retrieval and method credit."""
import gzip
import hashlib
import json
from pathlib import Path
from statistics import mean
import unittest

from episode_context import K, combine, describe, diversify, source_episodes
from hrem import replay
from method_memory import partition, training_examples

ROOT = Path(__file__).resolve().parents[2] / 'docs' / 'hermitcrab-relations' / 'hrem3'


def load(name):
    return json.loads((ROOT / name).read_text(encoding='utf8'))


class RecallTests(unittest.TestCase):
    def test_identical_source_stream(self):
        for split in (57013, 57037, 57059):
            train, test = partition(split)
            held = set(sum(test.values(), []))
            expected = training_examples(train, split + 270, 4)
            for row, (obs, hist, gains, valid) in zip(source_episodes(split, 4), expected, strict=True):
                self.assertNotIn(row['condition'], held)
                self.assertNotIn(row['condition'] ^ 255, held)
                self.assertEqual(row['vector'], obs + hist)
                self.assertEqual(row['gains'], [g if v else None for g, v in zip(gains, valid)])
                self.assertLessEqual(len(row['text']), 96)

    def test_query_ignores_future_and_ids(self):
        p = load('example.json')['past']
        amended = [dict(e, task_id=123, condition=7, gains=[5], next_answer=4) for e in p]
        self.assertEqual(describe(p), describe(amended))
        self.assertEqual(describe(p), describe([dict(e, x=e['x'] ^ 3, actual=e['actual'] ^ 3) for e in p]))
        with self.assertRaises(ValueError):
            describe([])

    def test_one_vote_per_complement_pair(self):
        rows = [{'condition': x} for x in (2, 253, 2, 41, 42)]
        self.assertEqual(diversify(range(5), rows), [0, 3, 4])

    def test_missing_method_and_zero_credit(self):
        baseline = [0.] + [1.] * 7
        self.assertEqual(combine(baseline, []), baseline)
        scores = combine(baseline, [{'gains': [0, None, 0, -1, 1, None, None, None]}] * K)
        self.assertEqual(scores[:5], [0., 1., .5, 0., 1.])

    def test_retrieved_decision(self):
        demo = load('example.json')
        decision = demo['decision']
        replay(demo['past'] + [demo['outcome']])
        self.assertEqual(describe(demo['past']), demo['query'])
        self.assertEqual(len(demo['sources']), K)
        self.assertEqual(len(diversify(range(K), demo['sources'])), K)
        self.assertEqual(combine(decision['base'], demo['sources']), decision['scores'])
        self.assertEqual(demo['outcome']['x'], decision['choices'][decision['selected']])
        self.assertNotEqual(demo['outcome']['x'], decision['choices'][decision['original']])

    def test_paired_scores(self):
        report = load('r6.json')
        for k, name in [('bank', 'bank.json'), ('example', 'example.json'), ('runs', 'runs.json.gz')]:
            self.assertEqual(hashlib.sha256((ROOT / name).read_bytes()).hexdigest(), report[k])
        with gzip.open(ROOT / 'runs.json.gz', 'rt', encoding='utf8') as f:
            rows = json.load(f)
        self.assertEqual(len(rows), 576)
        for tag, scores in report['scores'].items():
            domain, mode, budget = tag.split('/')
            series = [r['metrics'][budget] for r in rows if r['domain'] == domain and r['mode'] == mode]
            self.assertEqual(len(series), 48)
            for field, score in scores.items():
                self.assertAlmostEqual(mean(r[field] for r in series), score)
        credit = load('credit.json')
        for mode, counts in report['counts'].items():
            if not counts['recalled']:
                continue
            values = credit[mode + '/all']
            self.assertEqual(values['changed'], counts['changed'])
            self.assertEqual(sum(values[x] for x in ('better', 'equal', 'worse')), counts['changed'])


if __name__ == '__main__':
    unittest.main()

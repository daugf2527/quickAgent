"""No GPU or PyTorch needed to verify the finite tasks and recorded means."""
import hashlib
import json
from pathlib import Path
from random import Random
from statistics import mean
import unittest

from r7_tasks import ALL, RULES, build, change, run

ROOT = Path(__file__).resolve().parents[2] / 'docs' / 'hermitcrab-relations' / 'r7'


class RelationTasks(unittest.TestCase):
    def test_swaps_polarity_and_removal(self):
        rng = Random(7)
        for rule in RULES:
            actual = tuple(run(rule, i) for i in range(8))
            for label in range(6):
                new = change(rule, label, rng)
                self.assertIn(new, ALL)
                values = tuple(run(new, i) for i in range(8))
                self.assertEqual(values == actual, label == 0)
                self.assertEqual(values == (-1,) * 8, label == 4)

    def test_condition_truth(self):
        for r in RULES:
            i, p, j, v = r
            for state in range(8):
                after = run(r, state)
                if (state >> i) & 1 != p:
                    self.assertEqual(state, after)
                else:
                    self.assertIn(after ^ state, (0, 1 << j))
                    self.assertEqual((after >> j) & 1, (1, 0, 1 - ((state >> j) & 1))[v])

    def test_sentence_split(self):
        texts, rules, groups = build(size=300, test_size=120)
        self.assertEqual(len(texts), len(set(texts)))
        train = {i for k in ('train/A', 'train/C') for a,b,y in groups[k] for i in (a,b)}
        for name, rows in groups.items():
            for a, b, label in rows:
                self.assertEqual(rules[a] == rules[b], not label)
                if not name.startswith('train/'):
                    self.assertTrue(train.isdisjoint((a,b)))

    def test_release(self):
        report = json.loads((ROOT/'report.json').read_text(encoding='utf8'))
        audit = json.loads((ROOT/'audit.json').read_text(encoding='utf8'))
        self.assertEqual(audit['report'], hashlib.sha256((ROOT/'report.json').read_bytes()).hexdigest())
        self.assertEqual((audit['unique_pairs'], audit['replayed']), (214400, 9))
        self.assertEqual(len(report['runs']), 9)
        for arm, scores in report['means'].items():
            rows = [r for r in report['runs'] if r['mode'] == arm]
            self.assertEqual(len(rows), 3)
            for tag, metrics in scores.items():
                for m, value in metrics.items():
                    self.assertAlmostEqual(value, mean(r['scores'][tag][m] for r in rows))
        row = next(r for r in report['runs'] if r['seed'] == 7301 and r['mode'] == 'joint')
        self.assertEqual(hashlib.sha256((ROOT/'joint-7301.pt').read_bytes()).hexdigest(), row['sha'])


if __name__ == '__main__':
    unittest.main()

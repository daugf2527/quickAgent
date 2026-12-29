"""Standard-library tests for proposals, credit assignment and release artifacts."""
import gzip
import hashlib
import json
from pathlib import Path
from random import Random
from statistics import mean
import unittest

from hrem import episode, record, replay
from method_memory import (METHODS, implications, partition, proposals, select,
                           training_examples, world_for)

ROOT = Path(__file__).resolve().parents[2] / 'docs' / 'hermitcrab-relations' / 'hrem2'


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load(name):
    return json.loads((ROOT / name).read_text(encoding='utf8'))


class MethodTests(unittest.TestCase):
    def test_split_and_counterexamples(self):
        for split in (57013, 57037, 57059):
            train, test = partition(split)
            a, b = (set(sum(d.values(), [])) for d in (train, test))
            self.assertFalse(a & b)
            self.assertFalse({255 ^ f for f in a} & b)
            self.assertEqual(a | b, set(range(1, 255)))
            world, prefixes = world_for(test, 8511, True)
            self.assertEqual(len(set(world)), 12)
            for rule, (x, y) in zip(world, prefixes):
                self.assertNotEqual(x ^ rule[x], y ^ rule[y])

    def test_counterfactual_credit(self):
        for obs, hist, gains, valid in training_examples(partition(57013)[0], 8, 3):
            self.assertEqual((len(obs), len(hist), len(gains), len(valid)), (64, 64, 8, 8))
            self.assertTrue(valid[0])
            self.assertEqual(gains[0], 0)
            self.assertTrue(all(-8 <= n <= 8 for n in gains))

    def test_cover_is_exact_baseline(self):
        world, _ = world_for(partition(57013)[1], 8511, False)
        for i, rule in enumerate(world):
            expected = episode('cover', rule.__getitem__, i, 6)
            samples, events, rng = {}, [], Random(i)
            record(samples, events, rng.randrange(8), 'initial', rule.__getitem__)
            for _ in range(5):
                data = proposals(samples, events, rng)
                choices, obs, _ = data
                self.assertEqual(choices[0], expected[len(events)]['x'])
                for j in range(8):
                    scores = [float(k == j) for k in range(8)]
                    pick = select('safe', data, scores, rng)
                    self.assertGreaterEqual(obs[8*pick+1], obs[1])
                    self.assertNotIn(choices[pick], samples)
                record(samples, events, choices[0], 'cover', rule.__getitem__)

    def test_guard_margin_and_duplicate(self):
        choices = [3, 5, 1, 3, -1, -1, -1, -1]
        obs = [0.] * 64
        obs[1] = obs[17] = 1.
        data = choices, obs, []
        scores = [0., .9, .05, 1., 10., 0., 0., 0.]
        self.assertEqual(select('free', data, scores, None), 1)
        self.assertEqual(select('safe', data, scores, None), 0)
        scores[2] = .3
        self.assertEqual(select('safe', data, scores, None), 2)

    def test_implications_nonvacuous(self):
        items = ((0, 1), (2, 3), (1, 0))
        self.assertIn((1, 0, 1, 1), implications(items))
        self.assertNotIn((1, 1, 1, 0), implications(items))
        self.assertEqual(implications(((0, 1), (2, 3))), [])

    def test_release(self):
        fit, report, demo = map(load, ('fit.json', 'r5.json', 'example.json'))
        self.assertEqual(fit['weights'], sha(ROOT / 'weights.pt'))
        self.assertEqual(report['weights'], fit['weights'])
        self.assertEqual(report['example'], sha(ROOT / 'example.json'))
        self.assertEqual(report['runs'], sha(ROOT / 'runs.json.gz'))
        self.assertEqual(len(fit['losses']), 18)
        with gzip.open(ROOT / 'runs.json.gz', 'rt', encoding='utf8') as f:
            rows = json.load(f)
        self.assertEqual(len(rows), report['trials'])
        for tag, stats in report['scores'].items():
            domain, mode, k = tag.split('/')
            values = [r['metrics'][k] for r in rows if (r['domain'], r['mode']) == (domain, mode)]
            for name, expected in stats.items():
                self.assertAlmostEqual(mean(v[name] for v in values), expected)
        for events, decisions in zip(demo['logs'], demo['decisions']):
            self.assertEqual(len(replay(events)), 6)
            for e, d in zip(events[1:], decisions):
                self.assertEqual(len(d['code']), 8)
                self.assertTrue(all(len(row) == 8 for row in d['code']))
                self.assertEqual(e['x'], d['choices'][d['selected']])
                self.assertEqual(e['method'], METHODS[d['selected']])


if __name__ == '__main__':
    unittest.main()

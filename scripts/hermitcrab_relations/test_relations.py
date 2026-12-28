"""Local CPU checks; needs only the Python standard library."""
import hashlib
import json
from pathlib import Path
import unittest

from curiosity import backward_exclusions, collect, predict_map, support
from world import ACTIONS, N, execute, holds, signature, variants


class Relations(unittest.TestCase):
    def test_deleted_and_swapped(self):
        paths = set(variants((0, 1, 3)))
        self.assertTrue({(0,), (0, 3), (1, 0, 3)} <= paths)
        self.assertEqual(signature((0, 1)), signature((1, 0)))
        self.assertNotEqual(signature((0, 3)), signature((3, 0)))

    def test_conditional_equivalence(self):
        a, b = signature((0, 9)), signature((9, 0))
        self.assertEqual([i for i in range(N) if a[i] == b[i]], [1, 3, 5, 7])

    def test_contrapositive_not_converse(self):
        f = signature((0,))
        premise, conclusion = {0, 2}, {1, 3}
        self.assertTrue(holds(f, premise, conclusion))
        excluded = backward_exclusions(dict(enumerate(f)), conclusion)
        self.assertTrue(premise <= excluded)
        self.assertNotIn(6, excluded)
        self.assertIn(f[1], conclusion)
        self.assertNotIn(1, premise)
        self.assertNotIn(2, backward_exclusions({0: 1}, conclusion))

    def test_query_budget_and_recovery(self):
        calls = []

        def observe(op, x):
            calls.append((op, x))
            return execute((op,), x)

        data = collect(len(ACTIONS), 37, False, observe, 5, cover=True)
        self.assertEqual(len(calls), 60)
        self.assertEqual(len(set(calls)), 60)
        for op, s in enumerate(data):
            self.assertEqual(predict_map(s)[0], signature((op,)))

    def test_rare_case_revises_early_consensus(self):
        samples = {x: x for x in range(7)}
        self.assertEqual(predict_map(samples)[0][7], 7)
        samples[7] = 6
        self.assertEqual(predict_map(samples)[0][7], 6)
        self.assertEqual(support(1 << 7), (1, 2, 4))

    def test_artifact_replay(self):
        folder = Path(__file__).resolve().parents[2] / 'docs' / 'hermitcrab-relations'
        raw = (folder / 'adapter.json').read_bytes()
        meta = json.loads((folder / 'r3.json').read_text(encoding='utf8'))
        self.assertEqual(hashlib.sha256(raw).hexdigest(), meta['adapter'])
        obj = json.loads(raw)
        self.assertEqual(list(ACTIONS), obj['actions'])
        self.assertEqual(len(obj['features']), len(ACTIONS))
        for op, h in enumerate(obj['features']):
            samples = {int(k): v for k, v in obj['observations'][op].items()}
            self.assertEqual(len(samples), 4)
            expected, _ = predict_map(samples)
            scores = [sum(a*b for a, b in zip(h + [1.], col)) for col in zip(*obj['weight'])]
            pred = tuple(max(range(N), key=lambda y: scores[y*N+x]) for x in range(N))
            self.assertEqual(pred, expected)
            self.assertTrue(all(pred[x] == y for x, y in samples.items()))


if __name__ == '__main__':
    unittest.main()

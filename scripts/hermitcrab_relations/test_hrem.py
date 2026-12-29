"""No torch required. Run as a script with a ledger path for full event audit."""
import hashlib
import json
from pathlib import Path
from statistics import mean
import sys
import unittest

from hrem import HISTORY, MODES, episode, features, record, replay
from hrem_tasks import exam_world, split, table
from world import N

ROOT = Path(__file__).resolve().parents[2] / 'docs' / 'hermitcrab-relations' / 'hrem1'


def load(name):
    return json.loads((ROOT / name).read_text(encoding='utf8'))


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class HistoryTests(unittest.TestCase):
    def test_incompatible_ledger(self):
        events = episode('episode', lambda x: x ^ 1, 11, 6)
        self.assertEqual(len(replay(events)), 6)
        events[2]['prediction'] ^= 1
        with self.assertRaises(ValueError):
            replay(events)
        with self.assertRaises(ValueError):
            episode('cover', lambda x: x, 1, 3, prefix=(0, 0))

    def test_same_observations_different_history(self):
        def context(prefix):
            data, events = {}, []
            for x in prefix:
                record(data, events, x, 'probe', lambda i: i ^ int(i == 2))
            return [features(data, events, 3, flag) for flag in (True, False)]
        a, b = context([0, 1, 2]), context([2, 0, 1])
        self.assertNotEqual(a[0], b[0])
        self.assertEqual(a[1], b[1])
        self.assertFalse(any(a[1][-len(HISTORY):]))

    def test_counterexample_isolation(self):
        events = episode('episode', lambda x: x ^ int(x == 7), 42, 3, prefix=(0, 7))
        self.assertTrue(events[1]['miss'])
        self.assertEqual(events[2]['method'], 'isolate')
        self.assertEqual((events[2]['x'] ^ 7).bit_count(), 1)

    def test_split(self):
        train, held = split()
        test = {f for group in held.values() for f in group}
        self.assertEqual(set(train) | test, set(range(1, 255)))
        self.assertFalse(set(train) & test)
        self.assertFalse({f ^ 255 for f in train} & test)
        possible = {table(f, bit) for f in test for bit in (1, 2, 4)}
        for correction in (False, True):
            world, _ = exam_world(4701, correction)
            self.assertEqual(len(set(world)), 12)
            self.assertTrue(set(world) <= possible)

    def test_budget_and_common_prefix(self):
        world, prefixes = exam_world(4701, True)
        for mode in MODES:
            calls = []

            def query(x):
                calls.append(x)
                return world[0][x]

            events = episode(mode, query, 17, 6, lambda rows: [0.] * len(rows), prefixes[0])
            self.assertEqual((len(calls), len(set(calls))), (6, 6))
            self.assertEqual(tuple(calls[:2]), prefixes[0])
            self.assertTrue(events[1]['miss'])

    def test_frozen_artifacts(self):
        report, policy, demo = map(load, ('r4.json', 'policy.json', 'example.json'))
        self.assertEqual(policy['tasks'], split()[0])
        self.assertEqual(report['policy'], sha(ROOT / 'policy.json'))
        self.assertEqual(report['example'], sha(ROOT / 'example.json'))
        self.assertEqual(len(report['seeds']), 32)
        self.assertEqual(demo['scores'], report['runs']['mixed/transfer/4'][0])
        for tag, rows in report['runs'].items():
            self.assertEqual(len(rows), 32)
            for metric, value in report['scores'][tag].items():
                self.assertAlmostEqual(value, mean(r[metric] for r in rows))
        for h, events in zip(demo['features'], demo['logs']):
            self.assertEqual(len(replay(events)), 4)
            logits = [sum(x * w for x, w in zip(h + [1], col)) for col in zip(*demo['weight'])]
            pred = [max(range(N), key=lambda y: logits[y * N + x]) for x in range(N)]
            self.assertEqual(pred, events[-1]['after'])


def audit(path):
    report = load('r4.json')
    if sha(path) != report['ledger']:
        raise ValueError('ledger hash mismatch')
    check = unittest.TestCase()
    seen, prefixes = set(), {}
    count = 0
    with path.open(encoding='utf8') as f:
        for line in f:
            item = json.loads(line)
            tag, seed, logs = item['tag'], item['seed'], item['logs']
            correction = tag.startswith('correction/')
            world, forced = exam_world(seed, correction)
            check.assertEqual(len(logs), len(world))
            check.assertNotIn((tag, seed), seen)
            seen.add((tag, seed))
            i = report['seeds'].index(seed)
            repair = []
            for op, events in enumerate(logs):
                obs = replay(events)
                check.assertEqual(len(obs), 6)
                count += len(obs)
                for x, y in obs.items():
                    check.assertEqual(world[op][x], y)
                key = (correction, seed, op)
                first = tuple(obs)[:2 if correction else 1]
                check.assertEqual(first, prefixes.setdefault(key, first))
                if correction:
                    check.assertEqual(first, forced[op])
                    check.assertTrue(events[1]['miss'])
                    correct = [tuple(e['after']) == world[op] for e in events[1:]]
                    repair.append(next((j for j in range(5) if all(correct[j:])), 5))
            if correction:
                row = report['runs'][tag + '/repair'][i]
                check.assertAlmostEqual(row['capped_steps'], mean(repair))
                check.assertAlmostEqual(row['unresolved'], repair.count(5) / len(logs))
                check.assertAlmostEqual(row['stable_two'], mean(v <= 2 for v in repair))
            for k in report['budgets']:
                row = report['runs'][f'{tag}/{k}'][i]
                maps = [e[k - 1]['after'] for e in logs]
                hits = [maps[a][x] == world[a][x] for a, es in enumerate(logs)
                        for x in set(range(N)) - {e['x'] for e in es[:k]}]
                check.assertAlmostEqual(row['unseen'], mean(hits))
                check.assertAlmostEqual(row['exact'], mean(tuple(a) == b for a, b in zip(maps, world)))
                pairs = sum(es[j]['miss'] and es[j-1]['miss'] for es in logs for j in range(1, k))
                check.assertAlmostEqual(row['consecutive'], pairs / len(logs))
    check.assertEqual(len(seen), len(report['seeds']) * 2 * len(MODES))
    print('Verified trials:', len(seen), 'observations:', count)


if __name__ == '__main__':
    if len(sys.argv) == 2 and not sys.argv[1].startswith('-'):
        audit(Path(sys.argv[1]))
    else:
        unittest.main()

"""Fresh R3 stress test. Same inferred map rule and HCOM1 binding as R2."""
import argparse
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch

from backbone import digest
from curiosity import collect, predict_map
from r2 import observe, recover
from train import Exam
from world import ACTIONS, N, alternate


def teacher(domain, op, state):
    if domain == 'rare' and op >= 9:
        # A transition at just one vertex: pair coverage cannot certify it.
        vertex = (1, 6, 3)[op - 9]
        return state ^ (1 << (op - 9)) if state == vertex else state
    return observe(domain, op, state)


def exam_paths():
    rng = Random(801771)
    seen = set()
    paths = []
    while len(paths) < 384:
        p = tuple(rng.choices(range(len(ACTIONS)), k=rng.choice((10, 11))))
        q = alternate(p)
        if p != q and p not in seen and q not in seen:
            paths.append(p)
            seen.update((p, q))
    return paths


def truth(domain, path):
    values = list(range(N))
    for a in path:
        values = [teacher(domain, a, x) for x in values]
    return tuple(values)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--r1', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    torch.set_num_threads(1)
    h = torch.load(args.r1 / 'features.pt', map_location='cpu', weights_only=True)
    if list(ACTIONS) != json.loads((args.r1 / 'report.json').read_text(encoding='utf8'))['actions']:
        raise ValueError('incompatible action vocabulary')
    # Cache the linear solve across curricula: identical, frozen text features.
    projection = torch.linalg.pinv(torch.cat((h.double(), torch.ones(len(h), 1)), 1))
    seeds = list(range(217, 233))
    trials = []
    for domain in ('original', 'stress', 'rare'):
        for seed in seeds:
            for mode in ('random', 'curious', 'cover'):
                # Never acquire the rest of the truth table. Each budget takes
                # a snapshot of an identical prefix for that mode and seed.
                samples = collect(len(h), seed, mode == 'curious',
                                  lambda a, x: teacher(domain, a, x), 6, cover=mode == 'cover')
                for k in (3, 4, 5, 6):
                    data = [dict(list(s.items())[:k]) for s in samples]
                    maps = [predict_map(s)[0] for s in data]
                    target = torch.nn.functional.one_hot(torch.tensor(maps), N).transpose(1, 2)
                    w = (projection @ target.reshape(len(h), -1).double()).float()
                    ops = recover(h, w)
                    torch.testing.assert_close(ops, target.float(), atol=2e-5, rtol=0)
                    trials.append((domain, seed, mode, k, data, ops))
                    if (domain, seed, mode, k) == ('original', seeds[0], 'cover', 4):
                        artifact = dict(format='relation-lab-1', actions=ACTIONS, features=h.tolist(),
                                        weight=w.tolist(), observations=data, seed=seed,
                                        features_sha256=digest(args.r1 / 'features.pt'))
                        (args.out / 'adapter.json').write_text(json.dumps(artifact, ensure_ascii=False), encoding='utf8')
    paths = exam_paths()
    exams = {}
    for d in ('original', 'stress', 'rare'):
        exams[d] = Exam(paths, h.device, lambda p, d=d: truth(d, p))
    # Check BOTH branches after construction: an accidentally shared closure
    # can leave original scores intact while silently corrupting swapped paths.
    for d, exam in exams.items():
        maps = torch.tensor([truth(d, (op,)) for op in range(len(h))])
        exact = torch.nn.functional.one_hot(maps, N).transpose(1, 2).float()
        if exam.evaluate(exact, details=True)['both_maps'] != 1.0:
            raise RuntimeError(f'inconsistent evaluator for {d}')
    groups = {}
    for domain, seed, mode, k, data, ops in trials:
        scores = exams[domain].evaluate(ops, details=True)
        errors = 0
        for op, mapping in enumerate(ops.argmax(1).tolist()):
            for x, y in enumerate(mapping):
                if x in data[op]:
                    assert data[op][x] == y
                elif y != teacher(domain, op, x):
                    errors += 1
        group = groups.setdefault(f'{domain}/{mode}/{k * len(h)}', [])
        group.append(dict(scores, unseen_errors=errors))
    result = {key: {k: mean(row[k] for row in rows) for k in rows[0]} for key, rows in groups.items()}
    for key, rows in groups.items():
        result[key]['perfect_runs'] = sum(r['unseen_errors'] == 0 for r in rows)
        result[key]['endpoints_per_seed'] = [r['endpoint'] for r in rows]
    report = dict(results=result, seeds=seeds, chains=len(paths), depths=[10, 11],
                  adapter=digest(args.out / 'adapter.json'), features=digest(args.r1 / 'features.pt'),
                  source={p.name: digest(p) for p in Path(__file__).parent.glob('*.py')})
    (args.out / 'report.json').write_text(json.dumps(report, indent=2), encoding='utf8')
    print('R3 COMPLETE', len(trials))


if __name__ == '__main__':
    main()

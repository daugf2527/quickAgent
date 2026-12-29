"""R4: paired held-out worlds. Fit the R3 readout only on queried observations."""
import argparse
import json
from pathlib import Path
from random import Random
from statistics import mean, stdev

import torch

from backbone import digest
from fit_hrem import load_scorer
from hrem import MODES, episode, replay, snapshot
from hrem_tasks import exam_world, split
from r2 import recover
from train import codes, compose
from world import ACTIONS, N, alternate

SEEDS = tuple(range(4701, 4733))
BUDGETS = (3, 4, 5, 6)
FEATURE_SHA = '38c85a8cd51476cc39f39de93fa4565edca797410a7716e560c2d8f5d256e75a'


def chains():
    rng = Random(40897)
    paths, seen = [], set()
    while len(paths) < 256:
        p = tuple(rng.choices(range(len(ACTIONS)), k=rng.choice((12, 13))))
        q = alternate(p)
        if p != q and p not in seen and q not in seen:
            paths.extend([p, q])
            seen.update((p, q))
    return paths


def reference(world, paths):
    def rollout(path):
        v = list(range(N))
        for op in path:
            v = [world[op][x] for x in v]
        return v
    return torch.tensor([rollout(p) for p in paths])


def acquire(mode, seed, world, prefixes, scorer):
    logs = []
    for op, (rule, prefix) in enumerate(zip(world, prefixes)):
        calls = []

        def query(x):
            calls.append(x)
            return rule[x]

        events = episode(mode, query, seed * 100 + op, max(BUDGETS), scorer, prefix)
        if len(set(calls)) != len(calls) or len(calls) != max(BUDGETS):
            raise RuntimeError('bad budget')
        if prefix and not events[1]['miss']:
            raise RuntimeError('missing common counterexample')
        replay(events)
        logs.append(events)
    return logs


def bind(h, projection, logs, k):
    inferred = [events[k - 1]['after'] for events in logs]
    target = torch.nn.functional.one_hot(torch.tensor(inferred), N).transpose(1, 2)
    w = (projection @ target.reshape(len(h), -1).double()).float()
    ops = recover(h, w)
    torch.testing.assert_close(ops, target.float(), atol=2e-5, rtol=0)
    return ops, w


def metrics(ops, seq, answers, world, logs, k):
    predicted = ops.argmax(1)
    wrong = (predicted != torch.tensor(world)).sum().item()
    for op, events in enumerate(logs):
        for e in events[:k]:
            if predicted[op, e['x']].item() != e['actual']:
                raise RuntimeError('forgot an observation')
    good = compose(ops, seq).argmax(1) == answers
    repeated = sum(a['miss'] and b['miss'] for events in logs for a, b in zip(events, events[1:k]))
    return dict(unseen=1 - wrong / (len(world) * (N - k)),
                endpoint=good[::2].double().mean().item(),
                both=good.reshape(-1, 2 * N).all(1).double().mean().item(),
                exact=(predicted == torch.tensor(world)).all(1).double().mean().item(),
                consecutive=repeated / len(world))


def recovery(logs, world):
    # Last wrong snapshot + 1. Charge 5 if still wrong after 4 extra queries.
    times = []
    for events, truth in zip(logs, world):
        tail = [tuple(e['after']) == truth for e in events[1:]]
        times.append(max([i + 1 for i, ok in enumerate(tail) if not ok] or [0]))
    return dict(capped_steps=mean(times), stable_two=mean(t <= 2 for t in times),
                unresolved=mean(t == 5 for t in times))


def summarize(rows):
    result = {}
    for key, group in rows.items():
        result[key] = {m: mean(row[m] for row in group) for m in group[0]}
    paired = {}
    for key, group in rows.items():
        domain, mode, k = key.split('/')
        for baseline in ('cover', 'no_history'):
            if mode == baseline or (baseline == 'no_history' and mode != 'transfer'):
                continue
            base = rows[f'{domain}/{baseline}/{k}']
            stats = {}
            for m in group[0]:
                d = [a[m] - b[m] for a, b in zip(group, base)]
                stats[m] = [mean(d), 2.04 * stdev(d) / len(d) ** .5]
            paired[f'{key}-{baseline}'] = stats
    return result, paired


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--policy', type=Path, required=True)
    parser.add_argument('--features', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    torch.set_num_threads(1)
    policy = json.loads(args.policy.read_text(encoding='utf8'))
    if policy['tasks'] != split()[0] or digest(args.features) != FEATURE_SHA:
        raise ValueError('unexpected training split or R3 features')
    for name, sha in policy['code'].items():
        if digest(Path(__file__).with_name(name)) != sha:
            raise ValueError('policy source changed: ' + name)
    scorers = {m: load_scorer(policy, m) for m in MODES}
    h = torch.load(args.features, map_location='cpu', weights_only=True)
    projection = torch.linalg.pinv(torch.cat((h.double(), torch.ones(len(h), 1)), 1))
    args.out.mkdir(parents=True, exist_ok=False)
    paths = chains()
    seq = codes(paths, 'cpu')
    rows = {}
    with (args.out / 'ledger.jsonl').open('x', encoding='utf8') as ledger:
        for condition in ('mixed', 'correction'):
            for seed in SEEDS:
                world, prefixes = exam_world(seed, condition == 'correction')
                trials = {m: acquire(m, seed, world, prefixes, scorers[m]) for m in MODES}
                # Rollouts and full-table scores are never passed to selectors.
                answers = reference(world, paths)
                for mode, logs in trials.items():
                    tag = f'{condition}/{mode}'
                    ledger.write(json.dumps(dict(tag=tag, seed=seed, logs=logs)) + '\n')
                    if condition == 'correction':
                        rows.setdefault(tag + '/repair', []).append(recovery(logs, world))
                    for k in BUDGETS:
                        ops, w = bind(h, projection, logs, k)
                        row = metrics(ops, seq, answers, world, logs, k)
                        rows.setdefault(f'{tag}/{k}', []).append(row)
                        if (condition, seed, mode, k) == ('mixed', SEEDS[0], 'transfer', 4):
                            demo = dict(seed=seed, tag=tag, logs=[s[:k] for s in logs],
                                        features=h.tolist(), weight=w.tolist(), scores=row)
                            (args.out / 'example.json').write_text(json.dumps(demo), encoding='utf8')
            print(condition, 'complete', flush=True)
    result, paired = summarize(rows)
    report = dict(seeds=SEEDS, path_pairs=len(paths)//2, budgets=BUDGETS, features=FEATURE_SHA,
                  source=digest(Path(__file__)), policy=digest(args.policy),
                  example=digest(args.out / 'example.json'), ledger=digest(args.out / 'ledger.jsonl'),
                  scores=result, differences=paired, runs=rows)
    (args.out / 'r4.json').write_text(json.dumps(report, allow_nan=False), encoding='utf8')
    print('R4 complete', len(SEEDS) * 2 * len(MODES) * len(BUDGETS))


if __name__ == '__main__':
    main()

"""R6: paired retrieval controls, no updates on target worlds."""
from argparse import ArgumentParser
from collections import Counter
import gzip
import json
from pathlib import Path
from random import Random

import torch

from backbone import digest
from episode_bank import Bank, Encoder
from episode_context import K, combine, describe
from fit_methods import INITIALIZATIONS, SPLITS, MethodNet
from hrem import record
from method_memory import METHODS, partition, proposals, select, world_for
from r4 import BUDGETS, FEATURE_SHA, bind, metrics, recovery, reference
from r5 import summarize
from train import codes
from world import ACTIONS, alternate

R5_SHA = '9699317a19f64bf2d8ff2304072d46dbd44dcdc14a34e8ad8aa8da0400e0df29'
WORLDS = tuple(range(9201, 9217))
MODES = ('cover', 'free', 'random', 'structure', 'hce', 'hybrid')


def paths():
    rng = Random(174203)
    result, seen = [], set()
    while len(result) < 256:
        p = tuple(rng.choices(range(len(ACTIONS)), k=rng.choice((16, 17))))
        q = alternate(p)
        if p != q and p not in seen and q not in seen:
            seen.update((p, q))
            result.extend((p, q))
    return result


def ensemble(weights, split):
    result = []
    for seed in INITIALIZATIONS:
        model = MethodNet().eval()
        model.load_state_dict(weights[f'{split}-{seed}-1'])
        result.append(model)
    return result


def score(models, batch):
    evidence = torch.tensor([d[1] for d in batch], dtype=torch.float32)
    history = torch.tensor([d[2] for d in batch], dtype=torch.float32)
    return torch.stack([m(evidence, history)[0] for m in models]).mean(0).tolist()


def collect(mode, seed, models, bank, prefixes, query):
    # Only query(op, x) can see the simulator. Retrieval has no access to it.
    n = len(prefixes)
    rngs = [Random(seed * 100 + i) for i in range(n)]
    recall_rng = [Random(seed * 100 + i + 2000000) for i in range(n)]
    states, logs, traces = ([{} for _ in prefixes], [[] for _ in prefixes], [[] for _ in prefixes])
    for op, prefix in enumerate(prefixes):
        for x in prefix or (rngs[op].randrange(8),):
            record(states[op], logs[op], x, 'forced' if prefix else 'initial', lambda i: query(op, i))
    while len(logs[0]) < max(BUDGETS):
        if mode in ('hce', 'hybrid'):
            bank.encoder.encode([describe(log) for log in logs])
        batch = [proposals(s, e, r) for s, e, r in zip(states, logs, rngs)]
        for op, (data, base) in enumerate(zip(batch, score(models, batch))):
            choices, obs, hist = data
            ids, votes = [], []
            if mode not in ('cover', 'free'):
                ids, votes = bank.lookup(mode, logs[op], obs + hist, recall_rng[op])
            scores = combine(base, votes)
            old = select('free', data, base, None)
            j = select('cover' if mode == 'cover' else 'free', data, scores, None)
            traces[op].append(dict(choices=choices, base=base, scores=scores,
                                   original=old, selected=j, neighbors=ids))
            record(states[op], logs[op], choices[j], METHODS[j], lambda i: query(op, i))
    return logs, traces


def example(key, logs, traces, bank):
    for op, steps in enumerate(traces):
        for step, d in enumerate(steps):
            if d['choices'][d['original']] == d['choices'][d['selected']]:
                continue
            past = logs[op][:len(logs[op]) - len(steps) + step]
            rows = bank.pages[len(past)][0]
            votes = [{k: rows[i][k] for k in ('text', 'condition', 'gains')} for i in d['neighbors']]
            return dict(**key, op=op, query=describe(past), past=past, decision=d,
                        sources=votes, outcome=logs[op][len(past)])


@torch.no_grad()
def main():
    parser = ArgumentParser()
    for name in ('root', 'bank', 'weights', 'features', 'out'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--device', default='cpu')
    args = parser.parse_args()
    torch.set_num_threads(1)
    if digest(args.weights) != R5_SHA or digest(args.features) != FEATURE_SHA:
        raise ValueError('unexpected R5 or R1 checkpoint')
    weights = torch.load(args.weights, weights_only=True, map_location='cpu')
    h = torch.load(args.features, weights_only=True, map_location='cpu')
    projection = torch.linalg.pinv(torch.cat((h.double(), torch.ones(len(h), 1)), 1))
    encoder = Encoder(args.root, args.device)
    programs = paths()
    seq = codes(programs, 'cpu')
    args.out.mkdir(parents=True, exist_ok=False)
    rows, demo = [], None
    with gzip.open(args.out / 'ledger.jsonl.gz', 'wt', encoding='utf8', compresslevel=3) as ledger:
        for split in SPLITS:
            models = ensemble(weights, split)
            bank = Bank(args.bank, split, encoder)
            _, test = partition(split)
            for domain in ('mixed', 'correction'):
                for seed in WORLDS:
                    world, prefixes = world_for(test, seed, domain == 'correction')
                    answers = reference(world, programs)
                    for mode in MODES:
                        key = dict(split=split, domain=domain, seed=seed, mode=mode)
                        calls = []

                        def query(op, x):
                            calls.append((op, x))
                            return world[op][x]

                        logs, traces = collect(mode, seed, models, bank, prefixes, query)
                        if len(calls) != len(set(calls)) or len(calls) != 72:
                            raise RuntimeError('invalid query budget')
                        if mode == 'hce' and demo is None:
                            demo = example(key, logs, traces, bank)
                        data = dict(**key, logs=logs, decisions=traces)
                        ledger.write(json.dumps(data, allow_nan=False, separators=(',', ':')) + '\n')
                        scores = {}
                        if domain == 'correction':
                            scores['repair'] = recovery(logs, world)
                        for k in BUDGETS:
                            ops, _ = bind(h, projection, logs, k)
                            scores[str(k)] = metrics(ops, seq, answers, world, logs, k)
                        methods = Counter(e['method'] for log in logs for e in log if e['method'] in METHODS)
                        steps = [d for trace in traces for d in trace if d['neighbors']]
                        changed = sum(d['choices'][d['original']] != d['choices'][d['selected']] for d in steps)
                        rows.append(dict(**key, methods=methods, metrics=scores, recalled=len(steps), changed=changed))
                print(split, domain, len(rows), flush=True)
    scores, methods = summarize(rows)
    counts = {m: {k: sum(r[k] for r in rows if r['mode'] == m) for k in ('recalled', 'changed')} for m in MODES}
    with gzip.open(args.out / 'runs.json.gz', 'wt', encoding='utf8') as f:
        json.dump(rows, f, allow_nan=False)
    (args.out / 'example.json').write_text(json.dumps(demo, ensure_ascii=False, indent=2), encoding='utf8')
    report = dict(scores=scores, counts=counts, methods=methods, trials=len(rows), worlds=WORLDS,
                  models=INITIALIZATIONS, k=K, device=args.device, unique_queries=len(encoder.queries),
                  bank=digest(args.bank / 'bank.json'), weights=R5_SHA, features=FEATURE_SHA,
                  source={p.name: digest(p) for p in Path(__file__).parent.glob('*.py') if not p.name.startswith('test_')},
                  runs=digest(args.out / 'runs.json.gz'), ledger=digest(args.out / 'ledger.jsonl.gz'),
                  example=digest(args.out / 'example.json'))
    (args.out / 'r6.json').write_text(json.dumps(report, indent=2, allow_nan=False), encoding='utf8')
    print('R6 complete', len(rows)*len(BUDGETS), counts)


if __name__ == '__main__':
    main()

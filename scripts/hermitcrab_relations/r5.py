"""R5: compare method selectors at equal query cost on paired held-out worlds."""
from argparse import ArgumentParser
from collections import Counter, defaultdict
import gzip
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch

from backbone import digest
from fit_methods import INITIALIZATIONS, SPLITS, MethodNet
from hrem import record, replay
from method_memory import METHODS, MARGIN, partition, proposals, select, world_for
from r4 import BUDGETS, FEATURE_SHA, bind, metrics, recovery, reference
from train import codes
from world import ACTIONS, alternate

WORLDS = tuple(range(8511, 8527))
BASELINES = ('cover', 'random_safe')
LEARNED = ('no_memory', 'free', 'safe', 'free_no_memory')
MASKED = ('no_memory', 'free_no_memory')


def paths_for_test():
    rng = Random(64513)
    paths, seen = [], set()
    while len(paths) < 256:
        p = tuple(rng.choices(range(len(ACTIONS)), k=rng.choice((14, 15))))
        q = alternate(p)
        if p != q and p not in seen and q not in seen:
            paths.extend([p, q])
            seen.update((p, q))
    return paths


def models_for(weights, split):
    for mode in BASELINES:
        yield mode, None, None
    for seed in INITIALIZATIONS:
        for mode in LEARNED:
            model = MethodNet().eval()
            model.load_state_dict(weights[f'{split}-{seed}-{int(mode not in MASKED)}'])
            yield mode, seed, model


def collect(mode, model, seed, world, prefixes, demo=False):
    # Independent RNGs: random method choice must not perturb cover tie breaks.
    logs, traces = [], []
    for op, (truth, prefix) in enumerate(zip(world, prefixes)):
        rng = Random(seed * 100 + op)
        tie = Random(seed * 100 + op + 1000000)
        obs, events, decisions = {}, [], []
        for x in prefix or (rng.randrange(8),):
            record(obs, events, x, 'forced' if prefix else 'initial', truth.__getitem__)
        if prefix and not events[-1]['miss']:
            raise ValueError('missing counterexample')
        while len(events) < max(BUDGETS):
            data = proposals(obs, events, rng)
            choices, evidence, memory = data
            scores, code = None, None
            if model is not None:
                if mode in MASKED:
                    memory = [0.] * 64
                scores_t, code = model(torch.tensor([evidence]), torch.tensor([memory]))
                scores = scores_t[0].tolist()
            selector = 'free' if mode == 'free_no_memory' else mode
            j = select(selector, data, scores, tie)
            if selector != 'free' and evidence[8*j+1] < evidence[1]:
                raise RuntimeError('coverage regression')
            decision = dict(choices=choices, selected=j, scores=scores)
            if demo:
                decision.update(code=code[0].tolist(), evidence=evidence, memory=memory)
            decisions.append(decision)
            record(obs, events, choices[j], METHODS[j], truth.__getitem__)
        if len(replay(events)) != max(BUDGETS):
            raise ValueError('invalid query budget')
        logs.append(events)
        traces.append(decisions)
    return logs, traces


def summarize(rows):
    groups = defaultdict(list)
    methods = defaultdict(Counter)
    for r in rows:
        tag = r['domain'] + '/' + r['mode']
        methods[tag].update(r['methods'])
        for k, scores in r['metrics'].items():
            groups[tag + '/' + k].append(scores)
    return {k: {m: mean(r[m] for r in v) for m in v[0]} for k, v in groups.items()}, methods


@torch.no_grad()
def main():
    parser = ArgumentParser()
    parser.add_argument('--fit', type=Path, required=True)
    parser.add_argument('--features', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    torch.set_num_threads(1)
    fit = json.loads((args.fit / 'fit.json').read_text(encoding='utf8'))
    if digest(args.features) != FEATURE_SHA or digest(args.fit / 'weights.pt') != fit['weights']:
        raise ValueError('mismatched weights or R1 features')
    for name, sha in fit['source'].items():
        if digest(Path(__file__).with_name(name)) != sha:
            raise ValueError('training source changed: ' + name)
    weights = torch.load(args.fit / 'weights.pt', weights_only=True, map_location='cpu')
    h = torch.load(args.features, weights_only=True, map_location='cpu')
    projection = torch.linalg.pinv(torch.cat((h.double(), torch.ones(len(h), 1)), 1))
    args.out.mkdir(parents=True, exist_ok=False)
    paths = paths_for_test()
    seq = codes(paths, 'cpu')
    rows = []
    with gzip.open(args.out / 'ledger.jsonl.gz', 'wt', encoding='utf8', compresslevel=4) as ledger:
        for split in SPLITS:
            source, test = partition(split)
            if fit['tasks'][str(split)]['train'] != source:
                raise ValueError('unexpected split')
            models = list(models_for(weights, split))
            for domain in ('mixed', 'correction'):
                for seed in WORLDS:
                    world, prefixes = world_for(test, seed, domain == 'correction')
                    answers = reference(world, paths)
                    for mode, init, model in models:
                        demo = (split, seed, domain, mode, init) == (SPLITS[0], WORLDS[0], 'mixed', 'safe', INITIALIZATIONS[0])
                        logs, traces = collect(mode, model, seed, world, prefixes, demo)
                        key = dict(split=split, domain=domain, seed=seed, mode=mode, init=init)
                        data = dict(**key, logs=logs, decisions=traces)
                        ledger.write(json.dumps(data, allow_nan=False, separators=(',', ':')) + '\n')
                        if demo:
                            (args.out / 'example.json').write_text(json.dumps(data), encoding='utf8')
                        scores = {}
                        if domain == 'correction':
                            scores['repair'] = recovery(logs, world)
                        for k in BUDGETS:
                            ops, _ = bind(h, projection, logs, k)
                            scores[str(k)] = metrics(ops, seq, answers, world, logs, k)
                        count = Counter(e['method'] for log in logs for e in log if e['method'] in METHODS)
                        rows.append(dict(**key, metrics=scores, methods=count))
                print(split, domain, 'trials', len(rows), flush=True)
    scores, methods = summarize(rows)
    report = dict(scores=scores, counts=methods, trials=len(rows), path_pairs=len(paths)//2,
                  worlds=WORLDS, margin=MARGIN, features=FEATURE_SHA, weights=fit['weights'],
                  code={p.name: digest(p) for p in Path(__file__).parent.glob('*.py') if not p.name.startswith('test_')},
                  example=digest(args.out / 'example.json'), ledger=digest(args.out / 'ledger.jsonl.gz'))
    with gzip.open(args.out / 'runs.json.gz', 'wt', encoding='utf8') as f:
        json.dump(rows, f, allow_nan=False)
    report['runs'] = digest(args.out / 'runs.json.gz')
    (args.out / 'r5.json').write_text(json.dumps(report, indent=2, allow_nan=False), encoding='utf8')
    print('R5 complete', len(rows) * len(BUDGETS))


if __name__ == '__main__':
    main()

"""R6 audit: replay retrieval, choices and feedback, then score by table lookup."""
from argparse import ArgumentParser
import gzip
import json
from pathlib import Path
from statistics import mean

import torch

from audit_methods import check_trials, require, rollout
from backbone import digest
from episode_bank import Bank, Encoder
from episode_context import K
from fit_methods import SPLITS
from method_memory import partition, world_for
from r6 import MODES, R5_SHA, WORLDS, collect, ensemble, paths


@torch.no_grad()
def main():
    parser = ArgumentParser()
    for field in ('root', 'bank', 'weights', 'out'):
        parser.add_argument('--' + field, type=Path, required=True)
    parser.add_argument('--device', default='cpu')
    args = parser.parse_args()
    torch.set_num_threads(1)
    report = json.loads((args.out / 'r6.json').read_text(encoding='utf8'))
    require(digest(args.bank / 'bank.json') == report['bank'], 'bank checksum')
    require(digest(args.weights) == R5_SHA == report['weights'], 'weight checksum')
    for key, file in [('runs', 'runs.json.gz'), ('ledger', 'ledger.jsonl.gz'), ('example', 'example.json')]:
        require(digest(args.out / file) == report[key], key)
    with gzip.open(args.out / 'runs.json.gz', 'rt', encoding='utf8') as f:
        rows = json.load(f)
    weights = torch.load(args.weights, weights_only=True, map_location='cpu')
    encoder = Encoder(args.root, args.device)
    programs = paths()
    require(len(set(programs)) == 256, 'chain count')
    active, seen, cache = None, set(), {}
    lookups = 0
    with gzip.open(args.out / 'ledger.jsonl.gz', 'rt', encoding='utf8') as ledger:
        for row, line in zip(rows, ledger, strict=True):
            data = json.loads(line)
            fields = ('split', 'domain', 'seed', 'mode')
            key = tuple(row[k] for k in fields)
            require(key not in seen and key == tuple(data[k] for k in fields), 'identity')
            seen.add(key)
            split, domain, seed, mode = key
            if split != active:
                bank = Bank(args.bank, split, encoder)
                models = ensemble(weights, split)
                active = split
            if key[:3] not in cache:
                world, prefixes = world_for(partition(split)[1], seed, domain == 'correction')
                cache[key[:3]] = world, prefixes, rollout(world, programs)
            world, prefixes, answers = cache[key[:3]]
            logs, steps = collect(mode, seed, models, bank, prefixes, lambda op, x: world[op][x])
            require(logs == data['logs'] and steps == data['decisions'], 'retrieval replay')
            queries = [d for trace in steps for d in trace if d['neighbors']]
            require(len(queries) == row['recalled'], 'retrieval count')
            require(all(len(set(d['neighbors'])) == K for d in queries), 'neighbor count')
            lookups += len(queries)
            require(sum(d['choices'][d['original']] != d['choices'][d['selected']] for d in queries)
                    == row['changed'], 'query changes')
            selector = 'cover' if mode == 'cover' else 'free'
            check_trials(dict(data, mode=selector), row, world, prefixes, programs, answers)
    expected = {(s, d, w, m) for s in SPLITS for d in ('mixed', 'correction') for w in WORLDS for m in MODES}
    require(seen == expected, 'missing arm')
    for other in ('free', 'structure', 'random'):
        for domain in ('mixed', 'correction'):
            diffs = []
            for split in SPLITS:
                def group(m):
                    return mean(r['metrics']['6']['endpoint'] for r in rows if
                                (r['mode'], r['domain'], r['split']) == (m, domain, split))
                diffs.append(round(100 * (group('hce') - group(other)), 3))
            print(domain, 'hce minus', other, diffs)
    print('verified', len(rows), 'trials', 72*len(rows), 'observations', 4*len(rows), 'snapshots', lookups, 'retrievals')


if __name__ == '__main__':
    main()

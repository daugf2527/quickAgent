"""Replay R7-B scores, independently check action semantics and slot alignment."""
from argparse import ArgumentParser
import gzip
import json
from pathlib import Path

import torch

from backbone import digest
from r7_audit import require, infer, simulate, verify_corpus, direct_chains
from r7b_encode import original
from r7b_spans import variants
from r7b_train import ARMS, SEEDS, inputs, load, network, assess, prior_runs


def check_data(prior, folder, data, pairs):
    old, corpus = original(prior)
    counts = verify_corpus(old, corpus)
    n = len(old['x'])
    for key in ('x', 'gold'):
        require(torch.equal(data[key][:n].cpu(), old[key]), 'baseline changed')
    for tag, rows in old['pairs'].items():
        require(torch.equal(pairs[tag].cpu(), rows), 'split changed')
    meta = json.loads((folder/'meta.json').read_text(encoding='utf8'))
    require(digest(folder/'fresh.json.gz') == meta['fresh'], 'new corpus changed')
    with gzip.open(folder/'fresh.json.gz', 'rt', encoding='utf8') as f:
        extra = json.load(f)
    texts, rules = extra['texts'], extra['rules']
    require(set(texts).isdisjoint(corpus['texts']), 'text leak')
    require(len(texts) == len(set(texts)) == len(rules) == len(data['x'])-n, 'text count')
    gold = [[simulate(r, i) for i in range(8)] for r in rules]
    require(gold == data['gold'][n:].tolist(), 'fresh simulation')
    seen = set()
    for tag, rows in extra['groups'].items():
        require(len(rows) == 2400, 'group size')
        require((pairs[tag].cpu() - torch.tensor([n,n,0])).tolist() == rows, 'pair index')
        for a,b,y in rows:
            key = tuple(sorted((a,b)))
            require(key not in seen and a != b, 'duplicate fresh pair')
            seen.add(key)
            require(infer(rules[a], rules[b]) == y, 'wrong fresh label')
            require((gold[a] == gold[b]) == (y == 0), 'effect label')
    # Generator roles enter only this post-hoc check, never the extractor.
    names = '甲乙丙'
    for text, (i,p,j,v) in zip(corpus['texts']+texts, corpus['rules']+rules):
        _, pieces, _ = variants(text)
        expected = [names[i] if i >= 0 else None, ('已关闭','已开启')[p] if i >= 0 else None,
                    ('打开','关闭','切换')[v], names[j] if j >= 0 else None]
        require(pieces == expected, 'slot discrepancy: '+text)
    counts.update(fresh_pairs=len(seen), fresh_transitions=len(texts)*8, aligned=n+len(texts))
    return counts


@torch.no_grad()
def main():
    p = ArgumentParser()
    for key in ('data', 'prior', 'fit'):
        p.add_argument('--'+key, type=Path, required=True)
    p.add_argument('--device', default='cuda')
    args = p.parse_args()
    report = json.loads((args.fit/'report.json').read_text(encoding='utf8'))
    require(report['code'] == digest(Path(__file__).with_name('r7b_train.py')), 'model code')
    require(report['cache'] == digest(args.data/'meta.json'), 'cache metadata')
    data, pairs = load(args.data, args.device)
    counts = check_data(args.prior, args.data, data, pairs)
    old = list(prior_runs(args.prior/'fit', data, pairs))
    require(report['runs'][:9] == old and len(old) == 9, 'baseline')
    train = torch.cat([pairs['train/A'], pairs['train/C']])
    rows = report['runs'][9:]
    require([(r['arm'], r['seed']) for r in rows] == [(a,s) for a in ARMS for s in SEEDS], 'missing run')
    lookup = {k: v.tolist() for k,v in pairs.items() if not k.startswith('train/')}
    gold = data['gold'].tolist()
    for arm in ARMS:
        x, center, scale = inputs(data, train, arm)
        for row in [r for r in rows if r['arm'] == arm]:
            path = args.fit / f"{arm}-{row['seed']}.pt"
            require(digest(path) == row['sha'], 'checkpoint')
            saved = torch.load(path, map_location=args.device, weights_only=True)
            require(torch.equal(center, saved['center']) and torch.equal(scale, saved['scale']), 'normalization')
            net = network().to(x.device).eval()
            net.load_state_dict(saved['weights'])
            scores = assess(net, x, pairs, data['gold'])
            require(scores == row['scores'], 'score drift')
            z = torch.cat([net.encode(b) for b in x.split(4096)])
            maps = z.view(-1,8,8).argmax(1).tolist()
            rejected = (net.reject(z).flatten() > 0).tolist()
            direct_chains(maps, rejected, gold, lookup, scores)
            new = dict(lookup)
            for task in ('A','C'):
                new['cross/'+task] = lookup['fresh/'+task]
            direct_chains(maps, rejected, gold, new, dict(scores, **{'cross/effects': scores['fresh/effects']}))
        print('verified', arm, flush=True)
    counts.update(prior=len(old), models=len(rows), report=digest(args.fit/'report.json'), audit=digest(Path(__file__)))
    (args.fit/'audit.json').write_text(json.dumps(counts, indent=2), encoding='utf8')
    print('R7B verified', counts)


if __name__ == '__main__':
    main()

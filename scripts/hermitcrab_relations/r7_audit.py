"""R7 independent simulator, family checks and reload of every saved branch."""
import argparse
import gzip
import json
from pathlib import Path
from random import Random

import torch

from backbone import digest
from r7_train import ARMS, SEEDS, Branch, evaluate, normalized


def require(flag, message):
    if not flag:
        raise ValueError(message)


def simulate(rule, state):
    source, polarity, target, action = rule
    if target == -1:
        return -1
    bits = list(reversed(f'{state:03b}'))
    if source == -1 or int(bits[source]) == polarity:
        bits[target] = ('1', '0', str(1-int(bits[target])))[action]
    return int(''.join(reversed(bits)), 2)


def infer(left, right):
    i, p, j, v = left
    k, q, m, w = right
    if left == right:
        return 0
    if i == m and j == k and (p, v) == (q, w):
        return 1
    if (i, j, v) == (k, m, w) and p != q:
        return 2
    if -1 in (i, k) and (j, v) == (m, w):
        return 3
    if -1 in (j, m) and (i, p, v) == (k, q, w):
        return 4
    if (i, p, j) == (k, q, m) and v != w:
        return 5
    raise ValueError((left, right))


def verify_corpus(data, corpus):
    rules, texts, groups = (corpus[k] for k in ('rules', 'texts', 'groups'))
    require(len(set(texts)) == len(texts) == len(rules) == len(data['x']), 'text index')
    gold = [[simulate(r, i) for i in range(8)] for r in rules]
    require(gold == data['gold'].tolist(), 'execution mismatch')
    pairs, used = set(), {}
    for key, rows in groups.items():
        split, arm = key.split('/')
        require(rows == data['pairs'][key].tolist(), 'training index mismatch')
        require(len(rows) == (100000 if split == 'train' else 2400), 'group size')
        for a, b, label in rows:
            pair = min(a, b), max(a, b)
            require(pair not in pairs and a != b, 'duplicate')
            pairs.add(pair)
            require(infer(rules[a], rules[b]) == label, 'pair mismatch')
            require((gold[a] == gold[b]) == (label == 0), 'effect equivalence')
            used.setdefault(split, set()).update((a, b))
            for idx in (a, b):
                text = texts[idx]
                require((text[1] in '桥港园') == (split in ('entity', 'cross')), 'site leak')
                require((text[4:].startswith(('直接', '执行', '检查'))) == (split in ('wording', 'cross')), 'style leak')
    require(all(used['train'].isdisjoint(ids) for s, ids in used.items() if s != 'train'), 'sentence overlap')
    return dict(unique_pairs=len(pairs), transitions=len(gold)*8, used={k: len(v) for k,v in used.items()})


def direct_chains(maps, rejected, gold, groups, scores):
    for split in ('entity', 'wording', 'cross'):
        ids = sorted({i for arm in ('A', 'C') for a, b, _ in groups[split+'/'+arm]
                      for i in (a, b) if gold[i][0] >= 0})
        totals = {2: 0, 4: 0, 6: 0}
        rng = Random(99167)
        for _ in range(512):
            indices = rng.sample(ids, 6)
            for start in range(8):
                x = y = start
                for step, op in enumerate(indices, 1):
                    if rejected[op]:
                        break
                    x, y = gold[op][x], maps[op][y]
                    if step in totals:
                        totals[step] += int(x == y)
        for step, n in totals.items():
            require(n / 4096 == scores[split+'/effects'][f'chain{step}'], 'lookup mismatch')


@torch.no_grad()
def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--data', type=Path, required=True)
    parser.add_argument('--fit', type=Path, required=True)
    parser.add_argument('--device', default='cuda')
    args = parser.parse_args()
    torch.set_num_threads(2)
    folder = args.data
    info = json.loads((folder / 'data.json').read_text(encoding='utf8'))
    report = json.loads((args.fit / 'report.json').read_text(encoding='utf8'))
    require(digest(folder/'data.json') == report['data'], 'data changed')
    require(digest(folder/'corpus.json.gz') == info['corpus'], 'corpus changed')
    require(digest(folder/'features.pt') == info['features'], 'features changed')
    data = torch.load(folder/'features.pt', weights_only=True, map_location='cpu')
    with gzip.open(folder/'corpus.json.gz', 'rt', encoding='utf8') as f:
        corpus = json.load(f)
    result = verify_corpus(data, corpus)
    groups = {k: v.to(args.device) for k, v in data['pairs'].items()}
    train = torch.cat([groups['train/A'], groups['train/C']])
    x, center, scale = normalized(data['x'].to(args.device), train)
    gold = data['gold'].to(args.device)
    checked = set()
    for row in report['runs']:
        arm, seed = row['mode'], row['seed']
        file = args.fit / f'{arm}-{seed}.pt'
        require(row['sha'] == digest(file), 'checkpoint hash')
        ck = torch.load(file, map_location=args.device, weights_only=True)
        torch.testing.assert_close(ck['center'], center)
        torch.testing.assert_close(ck['scale'], scale)
        net = Branch().to(args.device).eval()
        net.load_state_dict(ck['weights'])
        inp = x.clone()
        if arm == 'hce_effect':
            inp[:, 256:] = 0
        scores = evaluate(net, inp, groups, gold, arm != 'pair_only')
        require(scores == row['scores'], 'metrics changed on reload')
        if arm != 'pair_only':
            z = torch.cat([net.encode(v) for v in inp.split(4096)])
            direct_chains(z.view(-1, 8, 8).argmax(1).tolist(), (net.reject(z).flatten()>0).tolist(),
                          gold.tolist(), corpus['groups'], scores)
        checked.add((arm, seed))
    require(checked == {(a, s) for a in ARMS for s in SEEDS}, 'missing checkpoints')
    result.update(replayed=len(checked), report=digest(args.fit/'report.json'))
    (args.fit/'audit.json').write_text(json.dumps(result, indent=2), encoding='utf8')
    print('audit complete', result)


if __name__ == '__main__':
    main()

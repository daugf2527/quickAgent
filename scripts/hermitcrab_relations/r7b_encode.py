"""Cache whole-minus-one encoding and matched isolated spans for R7-B."""
from argparse import ArgumentParser
import gzip
import json
from pathlib import Path

import torch

from backbone import digest
from r7_encode import encode
from r7_tasks import run
from r7b_spans import fresh, variants

MANIFEST = '9dfa91956162d5b8e361e9435298419ee695da1c8e51ddc4c05a0826580905ed'


def original(prior):
    folder = prior / 'matched'
    if digest(folder/'data.json') != MANIFEST:
        raise ValueError('wrong R7 baseline')
    meta = json.loads((folder/'data.json').read_text(encoding='utf8'))
    for f, k in [('features.pt', 'features'), ('corpus.json.gz', 'corpus')]:
        if digest(folder/f) != meta[k]:
            raise ValueError('R7 data mismatch')
    with gzip.open(folder/'corpus.json.gz', 'rt', encoding='utf8') as f:
        corpus = json.load(f)
    return torch.load(folder/'features.pt', map_location='cpu', weights_only=True), corpus


def main():
    parser = ArgumentParser()
    for key in ('prior', 'root', 'out'):
        parser.add_argument('--'+key, type=Path, required=True)
    parser.add_argument('--device', default='cuda')
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    data, corpus = original(args.prior)
    texts, rules, groups = fresh()
    prior_n = len(corpus['texts'])
    if not set(corpus['texts']).isdisjoint(texts):
        raise ValueError('fresh text overlap')
    with gzip.open(args.out/'fresh.json.gz', 'wt', encoding='utf8') as f:
        json.dump(dict(texts=texts, rules=rules, groups=groups), f, ensure_ascii=False)
    # Deduplicate before encoding. The frozen encoder does not learn from this pool.
    pool = {s: i for i, s in enumerate(texts)}
    def indices(s):
        return [pool.setdefault(t, len(pool)) if t is not None else -1 for t in s]
    removed, pieces, orders = [], [], []
    for s in corpus['texts'] + texts:
        cuts, chunks, order = variants(s)
        removed.append(indices(cuts))
        pieces.append(indices(chunks))
        orders.append(order)
    print('encoding', len(pool), 'distinct strings', flush=True)
    vectors, info = encode(args.root.resolve(), list(pool), args.device)
    vectors = torch.cat((vectors, torch.zeros(1, vectors.size(1))))
    x = torch.cat((data['x'], vectors[:len(texts)]))
    ix = torch.tensor(removed)
    delta = (x[:, None, :] - vectors[ix]) * (ix >= 0).unsqueeze(-1)
    data['x'] = x
    data.update(delta=delta, pieces=vectors[torch.tensor(pieces)], order=torch.tensor(orders))
    data['gold'] = torch.cat((data['gold'], torch.tensor([[run(r,s) for s in range(8)] for r in rules])))
    for tag, rows in groups.items():
        data['pairs'][tag] = torch.tensor(rows) + torch.tensor([prior_n, prior_n, 0])
    torch.save(data, args.out/'input.pt')
    info.update(original=MANIFEST, prior_n=prior_n, fresh_n=len(texts), unique_inputs=len(pool),
                features=digest(args.out/'input.pt'), fresh=digest(args.out/'fresh.json.gz'),
                code={p.name: digest(p) for p in Path(__file__).parent.glob('*.py')
                      if p.name in ('r7b_spans.py', 'r7b_encode.py', 'r7_encode.py', 'backbone.py')})
    (args.out/'meta.json').write_text(json.dumps(info, indent=2), encoding='utf8')
    print('R7B encoding complete', info['features'])


if __name__ == '__main__':
    main()

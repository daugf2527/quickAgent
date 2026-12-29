"""Diagnostic only: change neighborhood, not tokens, weights or order."""
import argparse
import gzip
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch

from backbone import digest
from r7d_candidates import LEX, BREAK, WIDTH
from r7d_train import Align, SEEDS, evaluate, inputs, load


def nearest(text, rng):
    # Never inspect the actual words. Where a clause has >2 candidates,
    # connect each to its closest horizontal neighbor(s) by character gap.
    parts = [(m.start(),m.end(),len(BREAK.findall(text,0,m.start()))) for m in LEX.finditer(text)]
    rng.shuffle(parts)
    graph = [[False]*WIDTH for _ in range(WIDTH)]
    for i,(a,b,k) in enumerate(parts):
        gaps = {j:max(c-b,a-d) for j,(c,d,l) in enumerate(parts) if k==l and i!=j}
        if gaps:
            best = min(gaps.values())
            for j,v in gaps.items():
                graph[i][j] = v == best
    return graph


@torch.no_grad()
def main():
    p = argparse.ArgumentParser()
    p.add_argument('--data',type=Path,required=True)
    p.add_argument('--fit',type=Path,required=True)
    args = p.parse_args()
    torch.set_float32_matmul_precision('high')
    d,groups,train,gold,_ = load(args.data,'cuda')
    with gzip.open(args.data/'corpus.json.gz','rt',encoding='utf8') as f:
        texts = json.load(f)['texts']
    rng = Random(87013)
    adj = torch.tensor([nearest(s,rng) for s in texts],device='cuda')
    modified = (adj!=d['adj']).flatten(1).any(1)
    if modified[train[:,:2]].any():
        raise ValueError('would change the training inputs')
    counts = {}
    for key,pairs in groups.items():
        idx = pairs[:,:2].flatten().unique()
        counts[key] = [int(modified[idx].sum()),len(idx)]
    d['adj'] = adj
    mode = 'bidirectional'
    x,m = inputs(d,mode)
    rows = []
    for seed in SEEDS:
        path = args.fit/f'{mode}-{seed}.pt'
        net = Align(mode).to('cuda').eval()
        net.load_state_dict(torch.load(path,weights_only=True)['net'])
        scores,_,_,_ = evaluate(net,x,m,groups,gold)
        rows.append(dict(seed=seed,sha=digest(path),scores=scores))
    avg = {k:{j:mean(s['scores'][k][j] for s in rows) for j in v} for k,v in rows[0]['scores'].items()}
    out = dict(counts=counts,runs=rows,means=avg,source=digest(Path(__file__)),meta=digest(args.data/'meta.json'))
    (args.fit/'locality.json').write_text(json.dumps(out,allow_nan=False))
    print('R7D locality', counts)


if __name__ == '__main__':
    main()

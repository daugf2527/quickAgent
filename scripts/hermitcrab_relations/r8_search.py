"""Budgeted R8 evaluation. The policy ranks before the exact checker executes."""
import argparse
import gzip
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch

from r8_expr import expression, make_split, mul, poly, reveal, show, valid_features
from r8_train import actions, digest, MODES, network, SEEDS, TEST, view


def disguise(puzzle):
    # Same atom becomes (xy)z on one side, x(yz) on the other. The ranker
    # still sees the original parentheses; only the evaluator knows equivalence.
    def sub(t,side):
        if t is None:
            return None
        x,y,z = [t+suffix for suffix in 'xyz']
        return mul(x,mul(y,z)) if side else mul(mul(x,y),z)
    def panel(items,side):
        return [b[:3]+tuple(sub(t,side) for t in b[3:]) for b in items]
    l,r,i,j = puzzle
    return panel(l,0),panel(r,1),i,j


def regroup(puzzle):
    def normalize(t):
        if t is None or isinstance(t,str):
            return t
        op,a,b = t
        a,b = normalize(a),normalize(b)
        if op=='*' and not isinstance(b,str) and b[0]=='*':
            return normalize(mul(mul(a,b[1]),b[2]))
        return op,a,b
    def panel(items):
        return [b[:3]+tuple(normalize(t) for t in b[3:]) for b in items]
    l,r,i,j = puzzle
    return panel(l),panel(r),i,j


def test_sets():
    for name in ('new','nested','wide'):
        yield name,make_split(name,TEST)
    # Matched counterfactual to isolate the cost of changing parentheses.
    xs = [disguise(p) for p in make_split('new',TEST)]
    yield 'hidden', xs
    yield 'regroup', [regroup(p) for p in xs]


def fetch(folder, meta, mode, seed):
    row = next(r for r in meta['runs'] if (r['mode'],r['seed'])==(mode,seed))
    path = folder/f'{mode}-{seed}.pt'
    if digest(path)!=row['sha']:
        raise ValueError(path)
    state = torch.load(path,map_location='cpu',weights_only=True)
    net = network(state['width'],2 if mode=='validity' else 1)
    net.load_state_dict(state['model'])
    return net.eval()


def exact_positions(q):
    left,right,_,_ = q
    # Ordered polynomial comparison is a free-algebra identity check, not
    # sampling an embedding or consulting the generator's intended answer.
    l = [[poly(x) for x in reveal(b)] for b in left]
    r = {(j,k):[poly(x) for x in reveal(b,k)] for j,b in enumerate(right)
         for k in range(1+int(b[0]=='bridge'))}
    return [p for p,(i,j,k) in enumerate(actions(left,right)) if any(x in r[j,k] for x in l[i])]


def example_trace(q,order):
    l,r,_,_ = q
    options = list(actions(l,r))
    trace = []
    for pos in order:
        i,j,alt = options[pos]
        a,b = l[i],r[j]
        addends = reveal(a),reveal(b,alt)
        shared = [show(x) for x in addends[0] if any(poly(x)==poly(z) for z in addends[1])]
        trace.append(dict(left=i,right=j,aux_choice=alt,exposed=[[show(x) for x in s] for s in addends],shared=shared))
        if shared:
            break
    return dict(left=[show(expression(b)) for b in l],right=[show(expression(b)) for b in r],steps=trace)


def summarize(rows):
    ranks = [r['rank'] for r in rows]
    result = {f'top{k}':mean(int(v<=k) for v in ranks) for k in (1,2,4,8)}
    result.update(mean_rank=mean(ranks), proposals=mean(r['choices'] for r in rows))
    for tag in ('bridge','factor','associate'):
        items = [r for r in rows if r['kind']==tag]
        result[tag] = mean(int(r['rank']==1) for r in items)
    return result


@torch.no_grad()
def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--fit',type=Path,required=True)
    ap.add_argument('--out',type=Path,required=True)
    args = ap.parse_args()
    args.out.mkdir(parents=True,exist_ok=False)
    torch.set_num_threads(2)
    torch.set_float32_matmul_precision('highest')
    meta = json.loads((args.fit/'fit.json').read_text())
    for f,h in meta['source'].items():
        if digest(Path(__file__).with_name(f))!=h:
            raise ValueError(f)
    models = {(m,s):fetch(args.fit,meta,m,s) for m in ('validity',*MODES) for s in SEEDS}
    runs, examples = [], {}
    with gzip.open(args.out/'ledger.jsonl.gz','wt') as stream:
        for domain,puzzles in test_sets():
            # Build inference features only; hidden has no identical surface subtrees.
            # batch_data's target tensor is unused here, so do not run the training
            # target constructor on the disguised terms.
            from r8_expr import example, pair_features
            buckets = {}
            vx,vy,hard = [],[],[]
            for idx,(l,r,_,_) in enumerate(puzzles):
                feats = [pair_features(l[i],r[j])+[alt] for i,j,alt in actions(l,r)]
                buckets.setdefault(len(feats),[]).append((idx,feats))
                for branch in (l[idx%len(l)],r[idx%len(r)]):
                    for good in (True,False):
                        a,b = example(branch,good)
                        vx.append(valid_features(a,b))
                        vy.append(int(poly(a)==poly(b)))
                        # Held-out rewrite direction, not a second training pass.
                        hard.append(valid_features(b,a))
            vx,vy,hard = torch.tensor(vx).float(),torch.tensor(vy),torch.tensor(hard).float()
            results = {s:{m:[None]*len(puzzles) for m in (*MODES,'random','count')} for s in SEEDS}
            for n,rows in buckets.items():
                ids,features = zip(*rows)
                x = torch.tensor(features,dtype=torch.float32)
                for s in SEEDS:
                    # Identical deterministic tie-breaking across policies.
                    rng = Random(s+n)
                    perms = torch.tensor([rng.sample(range(n),n) for idx in ids])
                    for m in (*MODES,'random','count'):
                        if m=='random':
                            score = torch.zeros(x.shape[:2])
                        elif m=='count':
                            score = x[:,:,26:42].sum(-1)
                        else:
                            score = models[m,s](view(x,m)).squeeze(-1)
                        permuted = score.gather(1,perms)
                        order = perms.gather(1,permuted.argsort(dim=1,descending=True,stable=True))
                        for idx,ranked in zip(ids,order.tolist()):
                            results[s][m][idx] = ranked
            # No feedback from this evaluation goes back into the rankers.
            correct = [exact_positions(q) for q in puzzles]
            if any(len(g)!=1 for g in correct):
                raise ValueError('ambiguous exact test')
            for s in SEEDS:
                for m,orders in results[s].items():
                    rows = []
                    for idx,order in enumerate(orders):
                        kind = puzzles[idx][1][0][0]
                        rank = order.index(correct[idx][0])+1
                        record = dict(domain=domain,seed=s,mode=m,index=idx,kind=kind,
                                      rank=rank,choices=len(order),order=order)
                        rows.append(record)
                        stream.write(json.dumps(record)+'\n')
                        if kind=='bridge' and m=='global' and s==SEEDS[0] and domain not in examples:
                            examples[domain] = example_trace(puzzles[idx],order)
                    runs.append(dict(domain=domain,mode=m,seed=s,scores=summarize(rows)))
                verifier = models['validity',s]
                pred,inv = verifier(vx).argmax(1),verifier(hard).argmax(1)
                scores = dict(direct=(pred==vy).double().mean().item(),inverse=(inv==vy).double().mean().item(),
                              false_accept=pred[vy==0].double().mean().item())
                runs.append(dict(domain=domain,mode='validity',seed=s,scores=scores))
            print('scored',domain,len(puzzles),flush=True)
    (args.out/'trace.json').write_text(json.dumps(examples,indent=2))
    means = {}
    for name in sorted({(v['domain'],v['mode']) for v in runs}):
        group = [r['scores'] for r in runs if (r['domain'],r['mode'])==name]
        means['/'.join(name)] = {k:mean(r[k] for r in group) for k in group[0]}
    report = dict(test=TEST,runs=runs,means=means,source=digest(Path(__file__)),fit=digest(args.fit/'fit.json'),
                  trace=digest(args.out/'trace.json'),ledger=digest(args.out/'ledger.jsonl.gz'))
    (args.out/'report.json').write_text(json.dumps(report,allow_nan=False))
    print('R8 evaluated')


if __name__=='__main__':
    main()

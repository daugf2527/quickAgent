"""Regenerate held-out questions, recompute selectors and audit all ordered rewrites."""
from argparse import ArgumentParser
from collections import Counter
from pathlib import Path
import gzip
import json
import torch
from r8_audit import key,verify
from r8_expr import expression
from r8_train import actions,digest
from r10_cases import ranker
from r11_teacher import library
from r11_cases import TEST,SUPPORT,make_batch,transform
from r11_replay import load,replay_batch,summarize


def require(test,reason):
    if not test:
        raise ValueError(reason)


def witness(t,atoms):
    if isinstance(t,str):
        return atoms[t]
    op,x,y = t
    l,r = witness(x,atoms),witness(y,atoms)
    if op=='*':
        a,b,c,d = l
        e,f,g,h = r
        return (a*e+b*g,a*f+b*h,c*e+d*g,c*f+d*h)
    return tuple(i+j if op=='+' else i-j for i,j in zip(l,r))


def check_case(q,rules,row):
    # Ordered word equality at each binding carries through every R8 context,
    # including reversal (the mirror of a word identity is also an identity).
    from r8_expr import reveal,walk
    from random import Random
    from functools import lru_cache
    @lru_cache(None)
    def binding(z):
        return str(key(z)) if z is not None else None
    def compact(view):
        return tuple([b[:3]+tuple(binding(z) for z in b[3:]) for b in p] for p in view)
    canonical = compact(q)
    for rule in [None,*rules]:
        require(compact(transform(q,rule))==canonical,'changed binding')
    moves = list(actions(*q))
    winner = moves[row['answer']]
    n = len(moves)
    try:
        hit,_ = verify((*canonical,*winner[:2]))
        require(hit==row['answer'],'positive identity')
    except ValueError:
        # Distinct but dependent bindings can expose an equality only after
        # factoring their internals. Check that exact pair in the full algebra.
        a,b,k = winner
        lhs = {key(t) for t in reveal(q[0][a])}
        rhs = {key(t) for t in reveal(q[1][b],k)}
        require(bool(lhs & rhs),'positive identity after expansion')
    # Treating distinct bindings as independent symbols is sufficient for a
    # positive proof but not for rejection. Exhibit noncommuting evaluations
    # on the original variables; collisions fall back to exact expansion.
    names = sorted({s for p in q for b in p for z in b[3:] if z is not None
                    for s,_ in walk(z) if isinstance(s,str)})
    rng = Random(11591)
    atoms = {z:tuple(rng.randint(-10000,10000) for _ in range(4)) for z in names}
    @lru_cache(None)
    def images(side,i,k):
        return {witness(t,atoms) for t in reveal(q[side][i],k)}
    for a,b,k in moves:
        if (a,b,k)!=winner and images(0,a,0) & images(1,b,k):
            left = {key(t) for t in reveal(q[0][a])}
            right = {key(t) for t in reveal(q[1][b],k)}
            require(not left.intersection(right),'second solution')
    for arm,ids in row['tries'].items():
        require(len(ids)==len(set(ids))==4 and all(0<=k<n for k in ids),'bad budget')
        require(arm=='raw' or ids[:2]==row['first'],'prefix drift')
    return n


def recheck(group):
    split,idx = group['split'],group['idx']
    require(group==replay_batch(_rank,_heads,_rules,split,idx),'prediction drift')
    batch = make_batch(_rank,split,idx)
    return sum(check_case(q,_rules,row) for q,row in zip(batch,group['rows']))


def main():
    p = ArgumentParser()
    for k in ('prior','teacher','fit','out'):
        p.add_argument('--'+k,type=Path,required=True)
    a = p.parse_args()
    torch.set_num_threads(1)
    meta = json.loads((a.fit/'fit.json').read_text())
    report = json.loads((a.out/'report.json').read_text())
    for k,h in meta['source'].items():
        require(digest(Path(__file__).with_name(k))==h,'source drift')
    require(report['source']==digest(Path(__file__).with_name('r11_replay.py')),'replay changed')
    require(digest(a.fit/'fit.json')==report['fit'],'model metadata')
    require(digest(a.out/'ledger.jsonl.gz')==report['ledger'],'ledger')
    require(digest(a.teacher)==meta['teacher'] and meta['prior']==digest(a.prior/'global-8101.pt'),'parent')
    rules = library(a.teacher)
    for x,y in rules:
        require(key(x)==key(y),'unsound lesson')
    heads = load(a.fit,meta)
    net = ranker(a.prior)
    # Linux/201 only. Fork read-only rankers after setting Torch to one thread.
    import multiprocessing as mp
    global _rank,_heads,_rules
    _rank,_heads,_rules = net,heads,rules
    pool = mp.get_context('fork').Pool(8)
    counts = Counter()
    details = {}
    with gzip.open(a.out/'ledger.jsonl.gz','rt') as f:
        for split in ('held','deep','shift'):
            groups,stats = [],Counter()
            for idx in range(TEST):
                group = json.loads(next(f))
                require((group['split'],group['idx'])==(split,idx),'wrong batch')
                groups.append(group)

                stats['choice_'+str(group['choice']['learned'])] += 1
                # Additional matched diagnostic: keep one original try, then
                # one new nonduplicate from the selected lesson's top two.
                for row in group['rows'][SUPPORT:]:
                    tries,target = row['tries'],row['answer']
                    route = tries[str(group['choice']['learned'])]
                    keep = tries['same'][:3]
                    keep = keep+[next(i for i in route[2:] if i not in keep)]
                    stats['protected'] += target in keep
                    stats['protected_loss'] += target in tries['same'] and target not in keep
            amounts = pool.map(recheck,groups,chunksize=2)
            counts.update(tasks=sum(len(g['rows']) for g in groups),candidates=sum(amounts),
                          views=5*sum(len(g['rows']) for g in groups))
            details[split]=stats
            for part in ('old','new'):
                require(summarize(groups,part)==report['scores'][split+'/'+part],'aggregation drift')
            print('verified',split,flush=True)
        require(not f.readline(),'trailing rows')
    pool.close()
    pool.join()
    out = dict(counts=counts,weights=len(heads),details=details,source=digest(Path(__file__)),
               report=digest(a.out/'report.json'))
    (a.out/'audit.json').write_text(json.dumps(out,indent=2))
    print('R11 verified',counts)


if __name__=='__main__':
    main()

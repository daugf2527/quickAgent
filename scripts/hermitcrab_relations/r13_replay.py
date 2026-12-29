"""R13 prequential evaluation. Each lesson precedes the next incoming ticket batch."""
from argparse import ArgumentParser
import gzip
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch
from r12_graph import bits, available, closure
from r12_train import digest
from r13_stream import (ROUNDS, SIZE, TESTS, TEST, TRAIN, observe, stream, downstream)
from r13_train import Value, MODES, SEEDS

BASELINES=('random','immediate','foundation','explore','history','mix')
ARMS=BASELINES+('static','no_explore','adaptive')


def load(fit,teacher):
    info=json.loads((fit/'fit.json').read_text())
    if digest(teacher)!=info['teacher']:
        raise ValueError('teacher changed')
    for f,h in info['source'].items():
        if digest(Path(__file__).with_name(f))!=h:
            raise ValueError(f)
    models={}
    for r in info['runs']:
        mode,seed=r['mode'],r['seed']
        path=fit/f'{mode}-{seed}.pt'
        if digest(path)!=r['sha']:
            raise ValueError(path)
        net=Value(mode)
        net.load_state_dict(torch.load(path,map_location='cpu',weights_only=True))
        models[mode,seed]=net.eval()
    if set(models)!={(m,s) for s in SEEDS for m in MODES}:
        raise ValueError('missing checkpoint')
    return models


def agents(models):
    for arm in ARMS:
        if arm in BASELINES:
            yield arm,None,None
        else:
            for seed in SEEDS:
                yield arm,seed,models['static' if arm=='static' else 'adaptive',seed]


@torch.inference_mode()
def choose(arm,net,opts,legal,t,rng):
    if arm=='random':
        return rng.choice(legal)
    if arm=='mix':
        return opts[('foundation','immediate','foundation','explore')[t%4]][0]
    if net is None:
        return opts[arm][0]
    candidates=dict(opts.values())
    if arm=='no_explore':
        # Forbid *all* untouched subtrees unless every proposal is untouched.
        candidates={i:x for i,x in candidates.items() if not x[15]} or candidates
    scores=net(torch.tensor(list(candidates.values()),dtype=torch.float32))
    return list(candidates)[int(scores.argmax())]


def stats(w,path):
    # Diagnostic only: no future inputs in the policy.
    requires=closure(w.graph)
    known=0
    covered=[]
    first=[]
    past_deps=0
    future=[0]*ROUNDS
    upcoming=0
    for t in reversed(range(ROUNDS)):
        future[t]=upcoming
        for j,v in enumerate(w.requests[t]):
            if v:
                upcoming |= requires[j]
    for t,i in enumerate(path):
        if i not in available(w.graph,known):
            raise ValueError('illegal lesson')
        known |= 1<<i
        if t and not past_deps & (1<<i):
            first.append(int(bool(future[t] & (1<<i))))
        for j,v in enumerate(w.requests[t]):
            if v:
                past_deps |= requires[j]
        covered.append(sum(w.requests[t][j] for j in bits(known)))
    changes=[t for t in range(1,ROUNDS) if w.topics[t]!=w.topics[t-1]]
    out=dict(rate=sum(covered)/(ROUNDS*SIZE),last8=sum(covered[-8:])/(8*SIZE),
             speculative=len(first),needed_later=sum(first))
    if changes:
        out['shock']=mean(covered[t]/SIZE for t in changes)
        out['post3']=mean(sum(covered[t:t+3])/(3*SIZE) for t in changes)
        out['recovered']=mean(max(covered[t:t+3])>=SIZE/2 for t in changes)
    return covered,out


def play(w,idx,arm,seed,net):
    rng=Random(33001+idx)
    links=downstream(w.graph)
    known=0
    path=[]
    for t in range(ROUNDS):
        opts=observe(w.graph,links,known,w.requests[:t])
        choice=choose(arm,net,opts,available(w.graph,known),t,rng)
        known |= 1<<choice
        path.append(choice)
    covered,out=stats(w,path)
    return dict(arm=arm,seed=seed,path=path,covered=covered,stats=out)


def summarize(rows):
    scores={}
    for arm in ARMS:
        runs=[r['stats'] for block in rows for r in block['runs'] if r['arm']==arm]
        scores[arm]={k:mean(x[k] for x in runs) for k in runs[0]}
    # Keep seeds together within each graph when estimating paired variation.
    paired={}
    for other in ('foundation','mix','no_explore','static'):
        def avg(b,m):
            return mean(r['stats']['rate'] for r in b['runs'] if r['arm']==m)
        d=[avg(b,'adaptive')-avg(b,other) for b in rows]
        rng=Random(40009)
        boot=sorted(mean(rng.choices(d,k=len(d))) for _ in range(2000))
        paired[other]=[mean(d),boot[50],boot[1949]]
    return dict(scores=scores,paired=paired)


def main():
    p=ArgumentParser()
    for name in ('teacher','fit','out'):
        p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args()
    models=load(a.fit,a.teacher)
    a.out.mkdir(exist_ok=False)
    ledger=a.out/'ledger.jsonl.gz'
    report={}
    train={stream('train',i).graph for i in range(TRAIN)}
    with gzip.open(ledger,'wt',encoding='utf8') as f:
        for split in TESTS:
            rows=[]
            for i in range(TEST):
                w=stream(split,i)
                if w.graph in train:
                    raise ValueError('graph overlap')
                block=dict(split=split,index=i,runs=[play(w,i,*agent) for agent in agents(models)])
                rows.append(block)
                f.write(json.dumps(block,separators=(',',':'))+'\n')
            report[split]=summarize(rows)
            print(split,[round(v['rate'],4) for v in report[split]['scores'].values()])
    data=dict(splits=report,source=digest(Path(__file__)),fit=digest(a.fit/'fit.json'),
              ledger=digest(ledger),streams=TEST,arms=ARMS,rounds=ROUNDS,size=SIZE)
    (a.out/'report.json').write_text(json.dumps(data,indent=2,allow_nan=False))
    print('R13 replayed')


if __name__=='__main__':
    main()

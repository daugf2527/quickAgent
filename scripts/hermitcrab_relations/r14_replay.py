"""Prequential R14 evaluation. Aggregate seeds within graphs before inference."""
from argparse import ArgumentParser
from concurrent.futures import ProcessPoolExecutor
import gzip
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch
from r12_train import digest
from r13_guard import replay as legacy
from r13_replay import play, load, stats
from r13_stream import SIZE, ROUNDS, downstream, observe
from r13_train import SEEDS as OLD
from r14_affect import TESTS, TEST, ACTIONS, BLOCK, feedback, world
from r14_train import SEEDS, MODES, Gate


ARMS=('foundation','explore','r13','guard',*MODES)


def restore(args):
    old=load(args.prior,args.teacher)
    m=json.loads((args.fit/'fit.json').read_text())
    assert m['teacher']==digest(args.teacher) and m['prior']==digest(args.prior/'fit.json')
    for file,sha in m['source'].items():
        assert digest(Path(__file__).with_name(file))==sha
    new={}
    for r in m['runs']:
        mode,seed=r['mode'],r['seed']
        path=args.fit/f'{mode}-{seed}.pt'
        assert digest(path)==r['sha']
        net=Gate(mode)
        net.load_state_dict(torch.load(path,map_location='cpu',weights_only=True))
        new[mode,seed]=net.eval()
    assert set(new)=={(m,s) for m in MODES for s in SEEDS}
    return old,new


@torch.inference_mode()
def decide(net,graph,history):
    links=downstream(graph)
    known=0
    path=[]
    modes=[]
    last=torch.zeros(8)
    state=torch.zeros_like(last)
    d=net.decay()
    for t in range(len(history)):
        past=history[:t]
        opts=observe(graph,links,known,past)
        if t%BLOCK==0:
            context=torch.tensor(opts['foundation'][1][:9])
            mode=ACTIONS[net.scores(context,last,state).argmax().item()]
            modes.append(mode)
        i=opts[mode][0]
        path.append(i)
        last=torch.tensor(feedback(past,history[t],known,i,links))
        state=d*state+(1-d)*last
        known|=1<<i
    return path,modes


def score(w,path):
    covered,raw=stats(w,path)
    # Split-specific switches can occur at t=31. Compare only full 3-round windows.
    changes=[t for t in range(1,ROUNDS-2) if w.topics[t]!=w.topics[t-1]]
    result={k:raw[k] for k in ('rate','last8','speculative','needed_later')}
    if changes:
        result['post3']=mean(sum(covered[t:t+3])/(3*SIZE) for t in changes)
    return result


def batch(w,i,old,new):
    rows=[]
    def add(arm,seed,path,modes=None):
        rows.append(dict(arm=arm,seed=seed,path=path,modes=modes,metrics=score(w,path)))
    for arm in ARMS[:2]:
        add(arm,None,play(w,i,arm,None,None)['path'])
    for arm in ('r13','guard'):
        for s in OLD:
            add(arm,s,legacy(w,i,old['adaptive',s],arm=='guard')['path'])
    for (mode,seed),net in new.items():
        add(mode,seed,*decide(net,w.graph,w.requests))
    return rows


def init(args):
    global MODELS
    torch.set_num_threads(1)
    MODELS=restore(args)


def block(pair):
    name,i=pair
    return dict(name=name,i=i,rows=batch(world(name,i),i,*MODELS))


def summarize(groups):
    scores={}
    rates={}
    for arm in ARMS:
        per=[[r['metrics'] for r in group['rows'] if r['arm']==arm] for group in groups]
        rates[arm]=[mean(x['rate'] for x in row) for row in per]
        scores[arm]={k:mean(x[k] for row in per for x in row) for k in per[0][0]}
    paired={}
    for arm in ARMS:
        if arm=='memory':
            continue
        diff=[a-b for a,b in zip(rates['memory'],rates[arm])]
        rng=Random(14401)
        dist=sorted(sum(rng.choices(diff,k=len(diff)))/len(diff) for _ in range(2000))
        paired[arm]=[mean(diff),dist[50],dist[1949]]
    return dict(scores=scores,paired=paired)


def main():
    p=ArgumentParser()
    for k in ('fit','out','teacher','prior'):
        p.add_argument('--'+k,type=Path,required=True)
    a=p.parse_args()
    a.out.mkdir(exist_ok=False)
    ledger=a.out/'ledger.jsonl.gz'
    results={}
    with ProcessPoolExecutor(4,initializer=init,initargs=(a,)) as pool, gzip.open(ledger,'wt') as f:
        for name in TESTS:
            groups=list(pool.map(block,[(name,i) for i in range(TEST)],chunksize=2))
            for g in groups:
                f.write(json.dumps(g,allow_nan=False)+'\n')
            results[name]=summarize(groups)
            print(name,[round(results[name]['scores'][arm]['rate'],4) for arm in ARMS])
    report=dict(arms=ARMS,splits=results,source=digest(Path(__file__)),
                fit=digest(a.fit/'fit.json'),ledger=digest(ledger))
    (a.out/'report.json').write_text(json.dumps(report,indent=2,allow_nan=False))
    print('R14 replayed')


if __name__=='__main__':
    main()

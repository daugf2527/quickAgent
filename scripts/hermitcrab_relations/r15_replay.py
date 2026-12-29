"""Paired R15 evaluation: pick before reading a probe or the next demand."""
import gzip
import json
from math import sqrt
from pathlib import Path
from random import Random
from statistics import mean,stdev
import torch
from r15_lab import LIMIT, TEST, SCENARIOS, ROUNDS, TABLE, Model, lab, features, signals, update
from r15_train import args, parent, digest, SEEDS, ARMS, Value

POLICIES=('random','confirm',*ARMS)


def restore(a):
    meta=json.loads((a.fit/'fit.json').read_text())
    assert meta['fit14']==digest(a.fit14/'fit.json') and tuple(meta['decay'])==parent(a)
    for f,sha in meta['source'].items():
        assert digest(Path(__file__).with_name(f))==sha
    nets={}
    for r in meta['runs']:
        arm,seed=r['arm'],r['seed']
        file=a.fit/f'{arm}-{seed}.pt'
        assert digest(file)==r['sha']
        net=Value(arm)
        net.load_state_dict(torch.load(file,map_location='cpu',weights_only=True))
        nets[arm,seed]=net.eval()
    assert set(nets)=={(m,s) for m in ARMS for s in SEEDS}
    return nets,meta['decay']


def credit(w,actions):
    ms=[Model() for _ in w.kits]
    hits=noisy=wasted=0
    # Judges alone see hidden law IDs and the other eight input rows.
    def good(j):
        m=ms[j]
        return (m.verified() and w.laws[j] is not None and
                all(TABLE[m.live[0]][x]==TABLE[w.laws[j]][x] for x in w.unseen[j]))
    for t,j in enumerate(actions):
        m=ms[j]
        noisy+=w.laws[j] is None
        wasted+=not m.live or m.verified()
        ms[j]=m.probe(w.probes[j][m.n])
        if t==11:
            early=sum(map(good,range(16)))
        if w.topics[t] is not None:
            hits+=sum(good(k) for k,v in enumerate(w.kits) if v==w.topics[t])
    true=sum(map(good,range(16)))
    observed=sum(m.verified() for m in ms)
    return dict(early=early,true=true,false=observed-true,noise=noisy/ROUNDS,
                redundant=wasted/ROUNDS,visited=len(set(actions)),
                coverage=hits/40 if any(t is not None for t in w.topics) else None)


@torch.inference_mode()
def play(worlds,arm,seed,net,decay):
    n=len(worlds)
    models=[[Model() for _ in range(16)] for _ in worlds]
    states=[(0.,)*8]*n
    actions=[[] for _ in worlds]
    rng=[Random(15_000_000+seed*TEST+i) for i in range(n)]
    for t in range(ROUNDS):
        if net is not None:
            x=[[features(m,k,w.topics[:t],states[i]) for m,k in zip(ms,w.kits)]
               for i,(ms,w) in enumerate(zip(models,worlds))]
            scores=net(torch.tensor(x)).tolist()
        for i,(ms,w) in enumerate(zip(models,worlds)):
            legal=[j for j,m in enumerate(ms) if m.n<LIMIT]
            rng[i].shuffle(legal)
            if arm=='random':
                j=legal[0]
            elif arm=='confirm':
                # Finish viable hypotheses; then start a new device. No lookahead.
                j=max(legal,key=lambda k:(bool(ms[k].live) and not ms[k].verified(),ms[k].n))
            else:
                j=max(legal,key=scores[i].__getitem__)
            actions[i].append(j)
            ms[j]=ms[j].probe(w.probes[j][ms[j].n])
            states[i]=update(states[i],signals(ms[j],w.topics[t]==w.kits[j]),decay)
    return [dict(index=i,arm=arm,seed=seed,actions=v,stats=credit(worlds[i],v)) for i,v in enumerate(actions)]


def aggregate(rows):
    scores={}
    grouped={}
    for arm in POLICIES:
        block=[r for r in rows if r['arm']==arm]
        scores[arm]={k:mean(r['stats'][k] for r in block) if v is not None else None
                     for k,v in block[0]['stats'].items()}
        grouped[arm]=[mean(r['stats']['true'] for r in block if r['index']==i) for i in range(TEST)]
    paired={}
    for arm in POLICIES:
        d=[a-b for a,b in zip(grouped['combined'],grouped[arm])]
        half=1.96*stdev(d)/sqrt(TEST)
        paired[arm]=[mean(d),mean(d)-half,mean(d)+half]
    return dict(scores=scores,paired=paired)


def main():
    a=args(True)
    nets,decay=restore(a)
    a.out.mkdir(exist_ok=False)
    ledger=a.out/'ledger.jsonl.gz'
    splits={}
    with gzip.open(ledger,'wt') as out:
        for split in SCENARIOS:
            worlds=[lab(split,i) for i in range(TEST)]
            rows=[]
            for arm in POLICIES:
                for seed in SEEDS:
                    rows.extend(play(worlds,arm,seed,nets.get((arm,seed)),decay))
            for r in rows:
                out.write(json.dumps(dict(split=split,**r))+'\n')
            splits[split]=aggregate(rows)
            print(split,splits[split]['scores']['combined'])
    report=dict(source=digest(Path(__file__)),fit=digest(a.fit/'fit.json'),ledger=digest(ledger),splits=splits)
    (a.out/'report.json').write_text(json.dumps(report,indent=2,allow_nan=False))
    print('R15 replayed')


if __name__=='__main__':
    main()

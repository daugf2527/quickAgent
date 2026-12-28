"""R15 action replay and separate certificate, transfer and false-positive audit."""
import gzip
import json
from collections import Counter,defaultdict
from pathlib import Path
from statistics import mean
from r15_lab import SCENARIOS, RULES, TEST, lab
from r15_replay import POLICIES, aggregate, play, restore
from r15_train import args, digest, SEEDS


def require(ok,why):
    if not ok:
        raise ValueError(why)


def truth(r,x):
    a,b,op=RULES[r]
    active=int(bool(x & (1<<a)))+int(bool(x & (1<<b)))
    return int({'and':active==2,'different':active==1,'or':active>0}[op])


ROWS=[[truth(r,x) for x in range(16)] for r in range(len(RULES))]


def judge(w,row):
    visits=[0]*16
    remaining=[set(range(len(RULES))) for _ in visits]
    first_unique=[None]*16
    valid=set()
    wrong=set()
    noise=0
    hits=0
    redundant=0
    require(len(row['actions'])==32,'wrong budget')
    for step,j in enumerate(row['actions']):
        require(0<=j<16 and visits[j]<8,'invalid move')
        redundant+=j in valid or j in wrong or not remaining[j]
        noise+=w.laws[j] is None
        x,y=w.probes[j][visits[j]]
        visits[j]+=1
        remaining[j]={k for k in remaining[j] if ROWS[k][x]==y}
        if len(remaining[j])==1:
            if first_unique[j] is None:
                first_unique[j]=visits[j]
            if visits[j]-first_unique[j]>=2:
                k=next(iter(remaining[j]))
                if w.laws[j] is None:
                    wrong.add(j)
                else:
                    require(k==w.laws[j],'incorrect law')
                    require(all(ROWS[k][u]==truth(w.laws[j],u) for u in w.unseen[j]),'bad transfer')
                    valid.add(j)
        else:
            wrong.discard(j)
        if step==11:
            early=len(valid)
        hits+=sum(w.kits[k]==w.topics[step] for k in valid)
    expected=dict(early=early,true=len(valid),false=len(wrong),noise=noise/32,
                  redundant=redundant/32,visited=sum(v>0 for v in visits),
                  coverage=hits/40 if w.topics[-1] is not None else None)
    require(row['stats']==expected,'incorrect scoring')
    return len({w.laws[j] for j in valid})


def main():
    a=args(True)
    nets,decay=restore(a)
    report=a.out/'report.json'
    summary=json.loads(report.read_text())
    ledger=a.out/'ledger.jsonl.gz'
    require(summary['ledger']==digest(ledger) and summary['fit']==digest(a.fit/'fit.json'),'hash mismatch')
    require(summary['source']==digest(Path(__file__).with_name('r15_replay.py')),'source mismatch')
    prefixes={}
    n=0
    counts=Counter()
    unique={}
    with gzip.open(ledger,'rt') as stream:
        for split in SCENARIOS:
            worlds=[lab(split,i) for i in range(TEST)]
            block=[]
            distinct=defaultdict(list)
            for w in worlds:
                for j,probes in enumerate(w.probes):
                    require(sorted([x for x,_ in probes]+list(w.unseen[j]))==list(range(16)),'input overlap')
                    if w.laws[j] is not None:
                        require(all(truth(w.laws[j],x)==y for x,y in probes),'bad controller')
            for arm in POLICIES:
                for seed in SEEDS:
                    expected=play(worlds,arm,seed,nets.get((arm,seed)),decay)
                    for i,line in enumerate(expected):
                        row=json.loads(next(stream))
                        require(row==dict(split=split,**line),'policy drift')
                        block.append(row)
                        distinct[arm].append(judge(worlds[i],row))
                        n+=1
                        if split not in ('clean','noise'):
                            # Burst, stable, silent and drift share rapid's observations and hidden demand prefix.
                            key=(seed,arm,i)
                            if split=='rapid':
                                prefixes[key]=row['actions']
                            else:
                                end=22 if split=='burst' else 13
                                require(prefixes[key][:end]==row['actions'][:end],'future demand leakage')
                                counts[split]+=1
            require(aggregate(block)==summary['splits'][split],'summary drift')
            unique[split]={k:mean(v) for k,v in distinct.items()}
            print('checked',split,n)
        require(not stream.read(),'trailing records')
    result=dict(weights=len(nets),trajectories=n,steps=n*32,paired=counts,unique_rules=unique,
                source=digest(Path(__file__)),report=digest(report))
    (a.out/'audit.json').write_text(json.dumps(result,indent=2))
    print('R15 verified',n,n*32)


if __name__=='__main__':
    main()

"""Post-hoc R13 diagnostic. New graph IDs, no policy refit or future context."""
from argparse import ArgumentParser
from collections import defaultdict
import gzip
import json
from pathlib import Path
from random import Random
from statistics import mean
from r12_graph import available, discover
from r12_train import digest
from r13_replay import choose, load, stats
from r13_stream import ROUNDS, SIZE, TEST, TESTS, TRAIN, downstream, observe, stream
from r13_train import SEEDS


def turnover(history):
    # Two recent jumps involving genuinely new needs, rather than returns.
    seen=set()
    jumps=0
    for t,row in enumerate(history):
        fresh=sum(value for i,value in enumerate(row) if i not in seen)
        if t>0 and t>=len(history)-8 and fresh>=SIZE*.65:
            jumps+=1
        seen.update(i for i,v in enumerate(row) if v)
    return jumps>=2


def replay(w,index,net,guard):
    links=downstream(w.graph)
    path=[]
    triggers=[]
    known=0
    rng=Random(33001+index)
    for t in range(ROUNDS):
        history=w.requests[:t]
        opts=observe(w.graph,links,known,history)
        if guard and turnover(history):
            i=opts['explore'][0]
            triggers.append(t)
        else:
            i=choose('adaptive',net,opts,available(w.graph,known),t,rng)
        known |= 1<<i
        path.append(i)
    covered,metrics=stats(w,path)
    selected=set()
    for t,i in enumerate(path):
        if i in selected or not set(w.recipes[i][1])<=selected:
            raise ValueError('invalid selection')
        selected.add(i)
        if sum(w.requests[t][j] for j in selected)!=covered[t]:
            raise ValueError('wrong credit')
    return dict(path=path,triggers=triggers,scores=metrics)


def main():
    p=ArgumentParser()
    for name in ('fit','teacher','out'):
        p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args()
    models=load(a.fit,a.teacher)
    blocked={stream('train',i).graph for i in range(TRAIN)}
    blocked.update(stream('stable',i).graph for i in range(TEST))
    a.out.mkdir(exist_ok=False)
    result={}
    ledger=a.out/'guard.jsonl.gz'
    prefixes={}
    with gzip.open(ledger,'wt',encoding='utf8') as f:
        for split in TESTS:
            pairs=defaultdict(list)
            for i in range(1000,1000+TEST):
                w=stream(split,i)
                if w.graph in blocked or discover(w.recipes)!=w.graph:
                    raise ValueError('overlap or graph drift')
                records=[]
                for seed in SEEDS:
                    pair=[replay(w,i,models['adaptive',seed],g) for g in (False,True)]
                    for g,r in enumerate(pair):
                        token=(i,seed,g)
                        if prefixes.setdefault(token,r['path'][:9])!=r['path'][:9]:
                            raise ValueError('prefix mismatch')
                    for m,r in zip(('base','guard'),pair):
                        for key,v in r['scores'].items():
                            pairs[m+'_'+key].append(v)
                    pairs['triggers'].append(len(pair[1]['triggers']))
                    records.append(pair)
                f.write(json.dumps([split,i,records],separators=(',',':'))+'\n')
            result[split]={k:mean(v) for k,v in pairs.items()}
            print(split,result[split]['base_rate'],result[split]['guard_rate'])
    info=dict(conditions=result,source=digest(Path(__file__)),ledger=digest(ledger),fit=digest(a.fit/'fit.json'),
              seeds=SEEDS,start=1000,count=TEST)
    (a.out/'guard.json').write_text(json.dumps(info,indent=2,allow_nan=False))
    print('R13 guard done')


if __name__=='__main__':
    main()

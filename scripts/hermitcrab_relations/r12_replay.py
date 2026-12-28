"""R12 closed-library lesson selection. Future demand used only to score and bound."""
import gzip
import json
from argparse import ArgumentParser
from collections import Counter
from pathlib import Path
from random import Random
import torch
from r11_teacher import library
from r12_graph import (TEST, TRAIN, SUPPORT, QUERY, available, bits, closure,
                       compile_one, features, generate, instantiate, planner)
from r12_train import SEEDS, MODES, Value, digest
from r8_expr import poly

CONDITIONS = ('mixed','diamond','short','long','shift')
ARMS = ('random','immediate','frequency','density','blind','graph','plan','oracle')


def episode(split, i):
    return generate('diamond' if split=='short' else split, i)


def load(fit,teacher):
    meta = json.loads((fit/'fit.json').read_text())
    if digest(teacher)!=meta['teacher']:
        raise ValueError('teacher mismatch')
    for name,h in meta['source'].items():
        if digest(Path(__file__).with_name(name))!=h:
            raise ValueError(name)
    models = {}
    for r in meta['runs']:
        mode,seed=r['mode'],r['seed']
        path=fit/f'{mode}-{seed}.pt'
        if digest(path)!=r['sha']:
            raise ValueError(path)
        m=Value(mode)
        m.load_state_dict(torch.load(path,map_location='cpu',weights_only=True))
        models[mode,seed]=m.eval()
    if set(models)!={(m,s) for m in MODES for s in SEEDS}:
        raise ValueError('incomplete training')
    return models


@torch.inference_mode()
def choose(mode,graph,counts,budget,index,net=None):
    rng=Random(1717+index)
    dist=closure(graph)
    mask=0
    path=[]
    best=planner(graph,counts) if mode in ('plan','oracle') else None
    for left in range(budget,0,-1):
        options=available(graph,mask)
        rng.shuffle(options)
        if net is not None:
            x=[features(graph,dist,counts,mask,left,i) for i in options]
            scores=net(torch.tensor(x,dtype=torch.float32)).tolist()
        elif best:
            scores=[counts[i]+best(mask|(1<<i),left-1) for i in options]
        elif mode=='frequency':
            # How many unsolved support tickets require this component?
            scores=[sum(c for c,d in zip(counts,dist) if d & (1<<i)) for i in options]
        elif mode=='density':
            scores=[max(c/(d & ~mask).bit_count() for c,d in zip(counts,dist)
                        if d & (1<<i) and (d & ~mask).bit_count()<=left) for i in options]
        elif mode=='immediate':
            scores=[counts[i] for i in options]
        elif mode=='random':
            scores=[0]*len(options)
        else:
            raise ValueError(mode)
        win=options[max(range(len(options)),key=scores.__getitem__)]
        mask |= 1<<win
        path.append(win)
    if best:
        best.cache_clear()
    return path


def play(split,index,models,rules):
    e=episode(split,index)
    budget=e.budget-int(split=='short')
    # Tickets require the named compiled lesson, not a proof by any other route.
    # Validate one fresh alpha-renamed instance per acquired node, not per ticket.
    verified=set()
    def run(mode,model=None):
        counts=e.new if mode=='oracle' else e.old
        path=choose(mode,e.graph,counts,budget,index,model)
        reg={}
        for i in path:
            program=compile_one(e.recipes[i],reg)
            if program is None or i in reg:
                raise ValueError('missing dependency or duplicate')
            reg[i]=program
            if i not in verified:
                a,b=instantiate(program,rules,f'{split}_{index}_{i}_')
                if poly(a)!=poly(b):
                    raise ValueError('incorrect macro')
                verified.add(i)
        return path
    arms={name:[run(name,models[name,s]) for s in SEEDS] if name in MODES else [run(name)] for name in ARMS}
    return dict(split=split,index=index,budget=budget,graph=e.graph,old=e.old,new=e.new,
                base=e.base,focus=e.focus,paths=arms)


def measure(rows):
    totals={}
    for mode in ARMS:
        runs=[]
        for k in range(len(rows[0]['paths'][mode])):
            acc=Counter()
            for r in rows:
                path=r['paths'][mode][k]
                acc.update(old=sum(r['old'][i] for i in path),new=sum(r['new'][i] for i in path),
                           first_zero=int(not r['old'][path[0]]),base_first=int(path[0]==r['base']),
                           focus=int(r['focus'] in path))
            runs.append({key:v/(len(rows)*({'old':SUPPORT,'new':QUERY}.get(key,1))) for key,v in acc.items()})
        totals[mode]=dict(runs=runs,mean={key:sum(t[key] for t in runs)/len(runs) for key in runs[0]})
    return totals


def main():
    p=ArgumentParser()
    for name in ('fit','out','teacher'):
        p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args()
    models=load(a.fit,a.teacher)
    rules=library(a.teacher)
    a.out.mkdir(exist_ok=False)
    ledger=a.out/'ledger.jsonl.gz'
    train={generate('train',i).graph for i in range(TRAIN)}
    metrics={}
    with gzip.open(ledger,'wt',encoding='utf8') as stream:
        for split in CONDITIONS:
            rows=[play(split,i,models,rules) for i in range(TEST)]
            for r in rows:
                if r['graph'] in train:
                    raise ValueError('exact training graph')
                stream.write(json.dumps(r,separators=(',',':'))+'\n')
            metrics[split]=measure(rows)
            print(split,[round(v['mean']['new'],4) for v in metrics[split].values()])
    report=dict(scores=metrics,source=digest(Path(__file__)),fit=digest(a.fit/'fit.json'),
                ledger=digest(ledger),conditions=CONDITIONS,arms=ARMS,test=TEST,seeds=SEEDS)
    (a.out/'report.json').write_text(json.dumps(report,indent=2,allow_nan=False))
    print('R12 replayed')


if __name__=='__main__':
    main()

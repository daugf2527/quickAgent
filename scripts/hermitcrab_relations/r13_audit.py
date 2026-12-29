"""Recompute R13 commitments, ticket scores and actual later use from raw recipes."""
from argparse import ArgumentParser
from collections import Counter
import gzip
import json
from pathlib import Path
from statistics import mean

from r11_teacher import library
from r12_graph import compile_one,discover,instantiate
from r12_train import digest
from r13_replay import agents,load,play,summarize,ARMS
from r13_stream import ROUNDS,SIZE,TEST,TESTS,stream


def require(ok,what):
    if not ok:
        raise ValueError(what)


def algebra(expr):
    if isinstance(expr,str):
        return {(expr,):1}
    op,x,y=expr
    a,b=algebra(x),algebra(y)
    out=Counter()
    if op=='*':
        for left,c in a.items():
            for right,d in b.items():
                out[left+right]+=c*d
    else:
        out.update(a)
        for key,c in b.items():
            out[key]+=c if op=='+' else -c
    return {k:v for k,v in out.items() if v}


def certify(w,rules):
    require(discover(w.recipes)==w.graph,'leave-one-out edge mismatch')
    need={}
    programs={}
    while len(programs)<len(w.graph):
        before=len(programs)
        for i,r in enumerate(w.recipes):
            if i in programs:
                continue
            prog=compile_one(r,programs)
            if prog is not None:
                programs[i]=prog
                need[i]={i}.union(*(need[j] for j in r[1]))
                a,b=instantiate(prog,rules,str(i)+'_')
                require(a!=b and algebra(a)==algebra(b),'macro mismatch')
        require(len(programs)>before,'cycle')
    return need


def check(w,row,need):
    selected=set()
    seen=set()
    candidates={}
    used=set()
    met=set()
    require(len(row['path'])==ROUNDS,'wrong budget')
    for t,i in enumerate(row['path']):
        require(i not in selected and set(w.recipes[i][1])<=selected,'illegal path')
        if t and i not in seen:
            candidates[i]=t
        selected.add(i)
        requested={j for j,v in enumerate(w.requests[t]) if v}
        reached=selected & requested
        require(sum(w.requests[t][j] for j in reached)==row['covered'][t],'coverage')
        for j in requested:
            seen.update(need[j])
            for item in need[j] & candidates.keys():
                if t>candidates[item]:
                    met.add(item)
                    if j in reached:
                        used.add(item)
    s=row['stats']
    require(s['speculative']==len(candidates) and s['needed_later']==len(met),'novelty')
    require(sum(row['covered'])/(SIZE*ROUNDS)==s['rate'],'rate')
    return len(used)


def main():
    p=ArgumentParser()
    for name in ('fit','teacher','out'):
        p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args()
    models=load(a.fit,a.teacher)
    rules=library(a.teacher)
    meta=a.out/'report.json'
    report=json.loads(meta.read_text())
    ledger=a.out/'ledger.jsonl.gz'
    require(digest(ledger)==report['ledger'] and digest(a.fit/'fit.json')==report['fit'],'artifact drift')
    require(digest(Path(__file__).with_name('r13_replay.py'))==report['source'],'code drift')
    counts=Counter()
    references={}
    paid={}
    with gzip.open(ledger,'rt',encoding='utf8') as f:
        for split in TESTS:
            blocks=[]
            later={arm:[] for arm in ARMS}
            for i in range(TEST):
                w=stream(split,i)
                block=json.loads(next(f))
                require((block['split'],block['index'])==(split,i),'order')
                if split=='stable':
                    need=certify(w,rules)
                    references[i]=w.recipes,w.requests[:8],need,block
                    counts['macros']+=len(need)
                recipes,history,need,ref=references[i]
                require((w.recipes,w.requests[:8])==(recipes,history),'pairing')
                expected=list(agents(models))
                require(len(expected)==len(block['runs']),'missing arm')
                for row,prior,agent in zip(block['runs'],ref['runs'],expected):
                    # Ninth decision precedes the first divergent demand.
                    require(row['path'][:9]==prior['path'][:9],'prefix leak')
                    require(play(w,i,*agent)==row,'model drift')
                    later[row['arm']].append(check(w,row,need))
                    counts.update(traces=1,lessons=ROUNDS)
                blocks.append(block)
            require(summarize(blocks)==report['splits'][split],'score drift')
            paid[split]={arm:mean(data) for arm,data in later.items()}
            print('checked',split)
        require(not f.read(),'extra rows')
    info=dict(counts=counts,used_later=paid,weights=len(models),source=digest(Path(__file__)),report=digest(meta))
    (a.out/'audit.json').write_text(json.dumps(info,indent=2,allow_nan=False))
    print('R13 verified',counts)


if __name__=='__main__':
    main()

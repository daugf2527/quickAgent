"""Rebuild legal curricula, verify algebra and bound old/new optima by subset enumeration."""
from argparse import ArgumentParser
from collections import Counter
import gzip
from itertools import combinations
import json
from pathlib import Path

from r11_teacher import library
from r12_graph import TEST,TRAIN,instantiate,generate,QUERY,SUPPORT
from r12_train import digest
from r12_replay import CONDITIONS,ARMS,episode,load,play,measure


def require(ok,msg):
    if not ok:
        raise ValueError(msg)


def terms(t):
    if isinstance(t,str):
        yield (t,),1
        return
    op,a,b=t
    if op=='*':
        for x,c in terms(a):
            for y,d in terms(b):
                yield x+y,c*d
    else:
        yield from terms(a)
        for y,d in terms(b):
            yield y,d if op=='+' else -d


def canonical(t):
    result=Counter()
    for x,n in terms(t):
        result[x]+=n
    return {x:y for x,y in result.items() if y}


def audit_episode(r,rules,tally):
    e=episode(r['split'],r['index'])
    parents=[set(js) for op,js in e.recipes]
    require(all(sum(1<<i for i in js)==mask for js,mask in zip(parents,e.graph)),'bad probes')
    require(sum(e.old)==SUPPORT and sum(e.new)==QUERY,'wrong counts')
    def tree(i):
        op,children=e.recipes[i]
        return op,tuple(tree(j) for j in children)
    for j in range(len(parents)):
        a,b=instantiate(tree(j),rules,f'check_{j}_')
        require(a!=b and canonical(a)==canonical(b),'invalid composition')
        tally['macros']+=1
    for arm in ARMS:
        for path in r['paths'][arm]:
            learned=set()
            for j in path:
                require(parents[j]<=learned and j not in learned,'illegal path')
                learned.add(j)
            require(len(learned)==r['budget'],'spent unequal budget')
            tally['plans']+=1
            tally['choices']+=len(learned)
    def value(counts,ids):
        return sum(counts[i] for i in ids)
    menus=[]
    for ids in combinations(range(len(parents)),r['budget']):
        known=set(ids)
        if all(parents[i]<=known for i in ids):
            menus.append(ids)
    for name,counts in [('plan',e.old),('oracle',e.new)]:
        require(value(counts,r['paths'][name][0])==max(value(counts,s) for s in menus),'plan suboptimal')
    if r['split'] in ('diamond','short','long','shift'):
        require(not e.old[e.base] and not e.new[e.base],'immediate gain')
        require(any(e.focus in s for s in menus)==(r['split']!='short'),'incorrect reachability')
        require(all(e.base in s for s in menus if e.focus in s),'unnecessary foundation')
    tally.update(conditions=1,legal_sets=len(menus))


def main():
    p=ArgumentParser()
    for name in ('fit','out','teacher'):
        p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args()
    models=load(a.fit,a.teacher)
    rules=library(a.teacher)
    report=a.out/'report.json'
    r=json.loads(report.read_text())
    ledger=a.out/'ledger.jsonl.gz'
    require(r['ledger']==digest(ledger) and r['fit']==digest(a.fit/'fit.json'),'artifact drift')
    require(r['source']==digest(Path(__file__).with_name('r12_replay.py')),'source drift')
    train={generate('train',i).graph for i in range(TRAIN)}
    tally=Counter()
    references=[]
    detail={}
    with gzip.open(ledger,'rt',encoding='utf8') as f:
        for split in CONDITIONS:
            rows=[]
            wins=Counter()
            for i in range(TEST):
                row=json.loads(next(f))
                require(tuple(row['graph']) not in train,'train adjacency')
                require(row==json.loads(json.dumps(play(split,i,models,rules))),'prediction drift')
                audit_episode(row,rules,tally)
                rows.append(row)
                if split=='diamond':
                    references.append(row)
                if split in ('short','shift'):
                    ref=references[i]
                    require(all(row[k]==ref[k] for k in ('graph','old','base','focus')),'unpaired graph')
                    if split=='shift':
                        require(all(row['paths'][m]==ref['paths'][m] for m in ARMS if m!='oracle'),'query leak')
                    else:
                        require(row['new']==ref['new'],'unpaired short')
                for path in row['paths']['graph']:
                    gain=sum(row['new'][j] for j in path)
                    for arm in ('frequency','density','immediate','plan'):
                        other=sum(row['new'][j] for j in row['paths'][arm][0])
                        wins[arm+('_win' if gain>other else '_loss' if gain<other else '_tie')]+=1
            require(measure(rows)==r['scores'][split],'aggregate drift')
            detail[split]=wins
            print('checked',split)
        require(not f.read(),'extra records')
    out=dict(counts=tally,weights=len(models),paired=detail,report=digest(report),source=digest(Path(__file__)))
    (a.out/'audit.json').write_text(json.dumps(out,indent=2))
    print('R12 verified',tally)


if __name__=='__main__':
    main()

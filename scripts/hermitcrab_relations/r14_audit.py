"""Replay all policies, cross-check causal convolution and score from raw tickets."""
from argparse import ArgumentParser
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor
import gzip
import json
from pathlib import Path
from statistics import mean
import torch
import r14_replay as runner
from r12_train import digest
from r12_graph import discover
from r13_stream import observe, downstream, stream, TRAIN as OLD_TRAIN, TEST as OLD_TEST
from r14_affect import ACTIONS, TESTS, TEST, TRAIN, BLOCK, ROUNDS, SIZE, feedback, world
from r14_train import MODES


def require(ok,message):
    if not ok:
        raise ValueError(message)


@torch.inference_mode()
def verify(group):
    name,i=group['name'],group['i']
    old,new=runner.MODELS
    w=world(name,i)
    links=downstream(w.graph)
    rows=runner.batch(w,i,old,new)
    require(group['rows']==rows,'replay drift')
    hist=Counter()
    for r in rows:
        selected=set()
        known=0
        x=[]
        h=[]
        covered=[]
        for t,lesson in enumerate(r['path']):
            require(lesson not in selected and set(w.recipes[lesson][1])<=selected,'illegal')
            if r['arm'] in MODES:
                if t%BLOCK==0:
                    opts=observe(w.graph,links,known,w.requests[:t])
                    x.append(opts['foundation'][1][:9])
                h.append(feedback(w.requests[:t],w.requests[t],known,lesson,links))
            selected.add(lesson)
            known |= 1<<lesson
            covered.append(sum(w.requests[t][j] for j in selected))
        require(len(selected)==ROUNDS,'length')
        require(sum(covered)/(SIZE*ROUNDS)==r['metrics']['rate'],'rate')
        if r['arm'] in MODES:
            net=new[r['arm'],r['seed']]
            inputs=torch.tensor([x]),torch.tensor([h])
            values=net(*inputs)[0]
            indices=torch.tensor([ACTIONS.index(v) for v in r['modes']])
            gap=values.amax(1)-values.gather(1,indices[:,None]).flatten()
            require(gap.max().item()<2e-5,'batch vs online drift')
            hist.update(r['arm']+'/'+v for v in r['modes'])
    return hist


def main():
    p=ArgumentParser()
    for k in ('fit','out','teacher','prior'):
        p.add_argument('--'+k,type=Path,required=True)
    a=p.parse_args()
    report=a.out/'report.json'
    r=json.loads(report.read_text())
    file=a.out/'ledger.jsonl.gz'
    require(r['fit']==digest(a.fit/'fit.json') and r['source']==digest(Path(runner.__file__)), 'fit')
    require(r['ledger']==digest(file),'ledger')
    blocked={stream('train',i).graph for i in range(OLD_TRAIN)}
    blocked.update(stream('stable',k+i).graph for k in (0,1000) for i in range(OLD_TEST))
    blocked.update(world('train',i).graph for i in range(TRAIN))
    for i in range(TEST):
        w=world('stable',i)
        require(w.graph not in blocked and discover(w.recipes)==w.graph,'graph overlap')
        blocked.add(w.graph)
    with gzip.open(file,'rt') as f:
        groups=[json.loads(line) for line in f]
    require([(g['name'],g['i']) for g in groups]==[(n,i) for n in TESTS for i in range(TEST)],'split')
    prefixes={}
    counts=Counter()
    modes=defaultdict(Counter)
    with ProcessPoolExecutor(4,initializer=runner.init,initargs=(a,)) as pool:
        for group,hist in zip(groups,pool.map(verify,groups,chunksize=2)):
            name,i=group['name'],group['i']
            modes[name].update(hist)
            for row in group['rows']:
                # Action at index 8 still cannot see the first branch-specific ticket.
                k=(i,row['arm'],row['seed'])
                head=row['path'][:9]
                require(prefixes.setdefault(k,head)==head,'future prefix')
                counts.update(paths=1,actions=len(row['path']),batch_checks=len(row['modes'] or []))
    for name in TESTS:
        require(runner.summarize([g for g in groups if g['name']==name])==r['splits'][name],'aggregate')
    result=dict(counts=counts,modes=modes,graphs=TEST,weights=len(runner.MODES)*len(runner.SEEDS),
                source=digest(Path(__file__)),report=digest(report))
    (a.out/'audit.json').write_text(json.dumps(result,indent=2))
    print('R14 verified',counts)


if __name__=='__main__':
    main()

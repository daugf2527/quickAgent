"""Post-hoc only. Compare longer commitments on identical logged states, never at decision time."""
import gzip
import json
from argparse import ArgumentParser
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from statistics import mean
from r12_train import digest
from r13_stream import downstream, ROUNDS
from r14_affect import simulate, world, HORIZON, BLOCK


POINTS=(8,12,16)


def compare(g):
    w=world(g['name'],g['i'])
    links=downstream(w.graph)
    out=[]
    cache={}
    for r in g['rows']:
        if r['arm']!='memory':
            continue
        for t in POINTS:
            known=sum(1<<i for i in r['path'][:t])
            if (t,known) not in cache:
                def gain(n):
                    a=simulate(w,links,known,t,'explore',n)
                    b=simulate(w,links,known,t,'foundation',n)
                    return a-b
                cache[t,known]=(gain(HORIZON),gain(ROUNDS-t))
            short,long=cache[t,known]
            out.append((g['name'],t,short,long,int(r['modes'][t//BLOCK]=='explore')))
    return out


def main():
    p=ArgumentParser()
    p.add_argument('folder',type=Path)
    d=p.parse_args().folder
    file=d/'ledger.jsonl.gz'
    assert digest(file)==json.loads((d/'report.json').read_text())['ledger']
    with gzip.open(file,'rt') as f:
        groups=[g for g in map(json.loads,f) if g['name'] in ('rapid','burst','irregular')]
    with ProcessPoolExecutor(4) as pool:
        rows=[v for values in pool.map(compare,groups,chunksize=4) for v in values]
    summary={}
    for name,t in sorted({r[:2] for r in rows}):
        matches=[r[2:] for r in rows if r[:2]==(name,t)]
        summary[f'{name}/{t}']=dict(n=len(matches),gain12=mean(a for a,b,c in matches),
            remaining=mean(b for a,b,c in matches),selected=mean(c for a,b,c in matches),
            sign_flip=mean(a<=0<b for a,b,c in matches))
    data=dict(source=digest(Path(__file__)),ledger=digest(file),scores=summary)
    (d/'horizon.json').write_text(json.dumps(data,indent=2))
    print('R14 diagnostic',len(rows))


if __name__=='__main__':
    main()

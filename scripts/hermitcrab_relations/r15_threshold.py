"""Post-hoc, fixed actions: would stricter confirmation suppress false discoveries?"""
from argparse import ArgumentParser
from collections import Counter
from hashlib import sha256
from pathlib import Path
import gzip
import json
from r15_lab import SCENARIOS, TABLE, TEST, lab


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def confirmations(w,actions):
    visits=Counter(actions)
    for j,n in visits.items():
        live=set(range(len(TABLE)))
        streak=0
        for x,y in w.probes[j][:n]:
            prev=len(live)
            live={k for k in live if TABLE[k][x]==y}
            streak=streak+1 if prev==len(live)==1 else 0
        if streak:
            yield streak,w.laws[j] is not None


def main():
    p=ArgumentParser()
    p.add_argument('out',type=Path)
    out=p.parse_args().out
    ledger=out/'ledger.jsonl.gz'
    summary=json.loads((out/'report.json').read_text())
    assert digest(ledger)==summary['ledger']
    worlds={(k,i):lab(k,i) for k in SCENARIOS for i in range(TEST)}
    data={}
    with gzip.open(ledger,'rt') as f:
        for line in f:
            row=json.loads(line)
            group=data.setdefault(row['split']+'/'+row['arm'],Counter())
            group['n']+=1
            w=worlds[row['split'],row['index']]
            results=list(confirmations(w,row['actions']))
            for n in (1,2,3,4):
                for truth,name in [(True,'true'),(False,'false')]:
                    count=sum(t==truth and k>=n for k,t in results)
                    group[name+str(n)]+=count
                    if n==2:
                        assert count==row['stats'][name]
    stats=dict(source=digest(Path(__file__)),ledger=summary['ledger'],counts=data)
    (out/'threshold.json').write_text(json.dumps(stats,indent=2))
    print('R15 thresholds',len(data),sum(s['n'] for s in data.values()))


if __name__=='__main__':
    main()

"""R10 independent ordered polynomial audit, model reload, and matched sweep control."""
import gzip
import json
from argparse import ArgumentParser
from collections import Counter
from pathlib import Path

import torch

from r8_audit import key, verify
from r8_expr import expression
from r8_train import actions, digest
from r9_memory import required, allowed
from r9_train import THRESHOLD, SEEDS
from r10_cases import QUOTA, CAP, build, ranker, teachers
from r10_replay import ARMS, TEST, load_heads, replay, summarize


def require(x,what):
    if not x:
        raise ValueError(what)


def audit_case(t,alt):
    for q,proof in t.prefix:
        hit,_ = verify((*q,*proof[:2]))
        require(list(actions(*q))[hit]==proof and allowed(required(q,proof),t.missing),'prefix')
    winner = t.moves[t.answer]
    for case in (t,alt):
        hit,n = verify((*case.q,*winner[:2]))
        candidates = list(actions(*case.q))
        require(candidates[hit]==winner and sorted(candidates)==sorted(case.moves),'action mismatch')
        require(all(required(case.q,m)==req for m,req in zip(case.moves,case.needs)),'permissions')
    for a,b in zip(t.q,alt.q):
        require([key(expression(x)) for x in a]==[key(expression(x)) for x in b],'non-equivalent view')
    gap = set(t.needs[t.answer]) & set(t.missing)
    require(len(gap)==('open','one','two').index(t.mode),'wrong intervention')
    return n


def audit_arm(t,alt,row,v):
    seen = set(row['initial'])
    at = -1
    prev = -1
    for tick in v['trace']:
        k = tick['tick']
        require(prev<k<=6 and at<0,'bad clock')
        prev = k
        locked = set(t.missing[max(0,k-1):])
        order = alt.moves if tick['normalized'] else t.moves
        eligible = [t.moves.index(m) for m in order if not locked.intersection(required(t.q,m))]
        eligible = [i for i in eligible if i not in seen]
        budget = CAP-len(seen)+len(row['initial'])
        if 2<=k<=5 and tick['prob']<THRESHOLD:
            eligible = []
        expected = eligible[:min(QUOTA,budget)]
        if t.answer in expected:
            expected = expected[:expected.index(t.answer)+1]
            at = k
        require(tick['checked']==expected,'repeat, order or budget mismatch')
        seen.update(expected)
    require(at==v['at'] and len(seen)-len(row['initial'])==v['spent']<=CAP,'score mismatch')


def sweep(t,alt,row):
    # Additional no-router control. Same normalized arrival path + same final pass.
    v = row['arms']['normalize']
    seen = set(row['initial'])
    for z in v['trace']:
        seen.update(z['checked'])
    ids = [t.moves.index(m) for m in alt.moves if t.moves.index(m) not in seen]
    extra = ids[:min(QUOTA,CAP-v['spent'])] if v['at']<0 else []
    if t.answer in extra:
        extra = extra[:extra.index(t.answer)+1]
    return Counter(solved=int(v['at']>=0 or t.answer in extra),cost=v['spent']+len(extra))


def main():
    p = ArgumentParser()
    for k in ('prior','prev','fit','out'):
        p.add_argument('--'+k,type=Path,required=True)
    a = p.parse_args()
    torch.set_num_threads(1)
    info = json.loads((a.fit/'fit.json').read_text())
    results = json.loads((a.out/'report.json').read_text())
    for name,h in info['source'].items():
        require(digest(Path(__file__).with_name(name))==h,'stale dependency')
    require(results['fit']==digest(a.fit/'fit.json'),'model manifest')
    require(results['source']==digest(Path(__file__).with_name('r10_replay.py')),'eval source')
    require(results['ledger']==digest(a.out/'ledger.jsonl.gz'),'ledger changed')
    rank = ranker(a.prior)
    checks = Counter()
    control = {}
    with gzip.open(a.out/'ledger.jsonl.gz','rt') as log:
        for split in ('novel10','deeper10'):
            tasks = build(a.prior,split,TEST)
            by_view = {'plain':[], 'hidden':[]}
            for t,alt,view in tasks:
                checks.update(actions=audit_case(t,alt),cases=1)
            for seed in SEEDS:
                stop,wake = teachers(a.prev,seed)
                heads = load_heads(a.fit,info,seed)
                for t,alt,view in tasks:
                    row = json.loads(next(log))
                    require(row==replay(t,alt,view,seed,stop,wake,heads,rank),'replay drift')
                    by_view[view].append(row)
                    checks.update(rows=1)
                    if row['arms']:
                        require(t.answer not in row['initial'],'already solved')
                        for arm in ARMS:
                            audit_arm(t,alt,row,row['arms'][arm])
                        checks.update(arms=len(ARMS),paused=1)
                        control.setdefault(split+'/'+view,Counter()).update(sweep(t,alt,row))
                print('verified',split,seed,flush=True)
            for view,items in by_view.items():
                require(summarize(items)==results['scores'][split+'/'+view],'aggregation')
        require(not log.readline(),'trailing rows')
    summary = dict(source=digest(Path(__file__)),report=digest(a.out/'report.json'),counts=checks,
                   control=control,weights=len(info['runs']))
    (a.out/'audit.json').write_text(json.dumps(summary,indent=2))
    print('R10 verified',checks)


if __name__=='__main__':
    main()

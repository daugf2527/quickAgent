"""R16 replay, independent Boolean judge and same-state removal of local evidence."""
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
import gzip
import json
from pathlib import Path

import torch
from r15_lab import RULES
from r16_interest import Interest, LIMIT, ROUNDS, TEST, SCENARIOS, access, period, scene
from r16_replay import ARMS, aggregate, load, play
from r16_train import SEEDS, args, digest, select


def require(condition, why):
    if not condition:
        raise ValueError(why)


def boolean(k,x):
    a,b,op = RULES[k]
    ones = sum((x >> j)&1 for j in (a,b))
    return int({'and':ones==2,'or':ones>=1,'different':ones==1}[op])


def judge(w,panel,row):
    actions = row['actions']
    require(len(actions)==ROUNDS,'budget')
    pool = [set(range(len(RULES))) for _ in w.kits]
    visits = [0]*16
    unique_at = [None]*16
    verified = set()
    noisy = waste = resume = chances = hits = 0
    for t,j in enumerate(actions):
        require(j in panel[t] and visits[j]<LIMIT,'illegal probe')
        if t and panel[t]!=panel[t-1]:
            k = next((k for k in reversed(actions[:t]) if k in panel[t] and visits[k]<LIMIT),None)
            if k is not None and pool[k] and k not in verified:
                chances += 1
                resume += k==j
        noisy += w.laws[j] is None
        waste += not pool[j] or j in verified
        x,y = w.probes[j][visits[j]]
        require(x not in w.unseen[j],'held-out probe')
        visits[j] += 1
        pool[j] = {k for k in pool[j] if boolean(k,x)==y}
        if len(pool[j])==1:
            unique_at[j] = unique_at[j] or visits[j]
            if visits[j]-unique_at[j]>=2:
                verified.add(j)
        else:
            verified.discard(j)
        correct = {k for k in verified if w.laws[k] in pool[k]}
        if t==11:
            early = len(correct)
        hits += sum(w.topics[t]==w.kits[k] for k in correct)
    for k in correct:
        rule = next(iter(pool[k]))
        require(all(boolean(rule,x)==boolean(w.laws[k],x) for x in w.unseen[k]),'transfer')
    stats = dict(early=early,true=len(correct),false=len(verified-correct),noise=noisy/ROUNDS,
                 redundant=waste/ROUNDS,visited=len(set(actions)),coverage=hits/40 if any(
                 topic is not None for topic in w.topics) else None)
    require(row['stats']==stats and (resume,chances)==(row['resumes'],row['opportunities']),'scores')


@torch.inference_mode()
def ablate(rows,worlds,panels,model,decay):
    # Same visible evidence and legal actions; change ONLY the bound trace.
    counts = Counter()
    features,choices = [],[]
    for r,w,p in zip(rows,worlds,panels):
        s = Interest(decay)
        for t,j in enumerate(r['actions']):
            if t and p[t]!=p[t-1]:
                legal = [k for k in p[t] if s.models[k].n<LIMIT]
                features.append([s.row(k,kit) for k,kit in enumerate(w.kits)])
                choices.append((legal,j))
            s.step(j,w.kits[j],w.probes[j][s.models[j].n],w.topics[t])
    if features:
        x = select(torch.tensor(features),'bound')
        y = model(x).squeeze(-1).tolist()
        x[...,19:] = 0
        z = model(x).squeeze(-1).tolist()
        for a,b,(legal,j) in zip(y,z,choices):
            counts['reopen'] += 1
            # Count only strict reversals, not changes in tie-breaking.
            counts['strict_change'] += max(b[k] for k in legal)>b[j]+1e-6 and a[j]>=max(a[k] for k in legal)-1e-6
    return counts


def check(data):
    a,name,rows = data
    models,decay = load(a)
    worlds = [scene(name,i) for i in range(TEST)]
    panels = [access(i,period(name)) for i in range(TEST)]
    counts = Counter()
    cursor = 0
    for seed in SEEDS:
        for mode in ARMS:
            expected = play(worlds,panels,models,decay,mode,seed)
            batch = rows[cursor:cursor+TEST]
            require(batch==expected,'decision drift')
            cursor += TEST
            for w,p,r in zip(worlds,panels,batch):
                judge(w,p,r)
            if mode=='bound' and period(name):
                counts.update(ablate(batch,worlds,panels,models[mode,seed],decay))
    require(cursor==len(rows),'rows')
    swaps = {}
    if period(name):
        for dest,src in [('flat','bound'),('bound','flat')]:
            changed = []
            for seed in SEEDS:
                # Replace only the input clock, keeping the policy, worlds and RNG fixed.
                swapped = dict(models)
                swapped[dest,seed] = models[src,seed]
                changed.extend(play(worlds,panels,swapped,decay,dest,seed))
            for row in changed:
                i = row['index']
                judge(worlds[i],panels[i],row)
            original = [r for r in rows if r['mode']==src]
            swaps[src+'_'+dest] = compare(changed,original)
    comparisons = {m:compare([r for r in rows if r['mode']=='flat'],[r for r in rows if r['mode']==m])
                   for m in ARMS if m!='flat'}
    return name,aggregate(rows),dict(counts),swaps,comparisons


def compare(treatment,control):
    from statistics import mean,stdev
    from math import sqrt
    diff = [0.]*TEST
    for r,c in zip(treatment,control):
        require(r['index']==c['index'] and r['seed']==c['seed'],'unpaired')
        diff[r['index']] += (r['stats']['true']-c['stats']['true'])/len(SEEDS)
    delta = mean(diff)
    radius = 1.96*stdev(diff)/sqrt(TEST)
    return dict(score=mean(r['stats']['true'] for r in treatment),delta=delta,
                interval=[delta-radius,delta+radius],n=len(treatment))


def main():
    a = args(True)
    report = json.loads((a.out/'report.json').read_text())
    ledger = a.out/'ledger.jsonl.gz'
    require(report['ledger']==digest(ledger) and report['fit']==digest(a.fit/'fit.json'),'manifest')
    groups = {name:[] for name in SCENARIOS}
    with gzip.open(ledger,'rt') as f:
        for line in f:
            row = json.loads(line)
            groups[row.pop('scenario')].append(row)
    # Only compare histories with the SAME legal actions and visible observations.
    prefix_checks = {}
    for u,v,common in [('rapid','silent',13),('pause','long_pause',3)]:
        for i in range(TEST):
            w1,w2 = scene(u,i),scene(v,i)
            require(w1.probes==w2.probes and w1.kits==w2.kits,'world')
            require(w1.topics[:common-1]==w2.topics[:common-1],'history')
            require(access(i,period(u))[:common]==access(i,period(v))[:common],'panels')
        for x,y in zip(groups[u],groups[v]):
            require(x['actions'][:common]==y['actions'][:common],'prefix')
        prefix_checks[u+'/'+v] = len(groups[u])
    ablations,swaps,flat_pairs = {},{},{}
    with ProcessPoolExecutor(4) as workers:
        for k,stats,diagnostic,swap,pairs in workers.map(check,[(a,k,v) for k,v in groups.items()]):
            require(stats==report['splits'][k],'summary')
            ablations[k] = diagnostic
            swaps[k],flat_pairs[k] = swap,pairs
            print('verified',k)
    n = sum(map(len,groups.values()))
    record = dict(source=digest(Path(__file__)),report=digest(a.out/'report.json'),weights=12,baseline=3,
                  trajectories=n,steps=n*ROUNDS,diagnostic=ablations,swaps=swaps,
                  flat_pairs=flat_pairs,prefix_checks=prefix_checks)
    (a.out/'audit.json').write_text(json.dumps(record,indent=2))
    print('R16 verified',n)


if __name__=='__main__':
    main()

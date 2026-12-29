"""Matched counterfactual replay of R9 pending tasks; no online weight updates."""
from argparse import ArgumentParser
from collections import defaultdict
from pathlib import Path
from random import Random
from statistics import mean
import gzip
import json

import torch

from r8_train import digest
from r9_memory import (LIBRARY, LIMIT, RETRY, check, generate, stop_x, wake_x,
                       pause_state, restore_state)
from r9_train import SEEDS, TEST, THRESHOLD, net


def predict(folder, meta, head, seed):
    path = folder/f'{head}-{seed}.pt'
    row = next(r for r in meta['runs'] if (r['head'],r['seed'])==(head,seed))
    if digest(path)!=row['sha']:
        raise ValueError('wrong checkpoint')
    state = torch.load(path,map_location='cpu',weights_only=True)
    model = net(len(state['mu'])).eval()
    model.load_state_dict(state['weights'])
    def fn(x):
        values = ((torch.tensor(x).float()-state['mu'])/state['std']).clamp(-8,8)
        return model(values).flatten().sigmoid().tolist()
    return fn


def pause(t, stop):
    tried = ()
    for step in range(LIMIT):
        avail = t.available(tried)
        if not avail:
            return tried,'exhausted'
        if stop([stop_x(t,tried)])[0] >= THRESHOLD:
            return tried,'policy'
        k = avail[0]
        tried += (k,)
        if check(t.q,t.moves[k],t.missing):
            return tried,'solved'
    return tried,'budget'


def resume(t, tried, updates, restart=False, scramble=None):
    # A proof attempt is one checked pair. Cached certificates cost zero;
    # rechecking the same supplied prefix costs one attempt per certificate.
    locked = set(t.missing)-set(updates)
    cost = 0
    if restart:
        tried = ()
        for q,proof in t.prefix:
            if not check(q,proof,locked):
                raise RuntimeError('stale prefix')
            cost += 1
    choices = [i for i,p in enumerate(t.needs) if not locked.intersection(p) and i not in tried]
    if scramble is not None:
        Random(scramble).shuffle(choices)
    used = []
    for i in choices[:RETRY-cost]:
        cost += 1
        used.append(i)
        if check(t.q,t.moves[i],locked):
            return [1,cost,used]
    return [0,cost,used]


def ratio(a,b):
    return a/b if b else 0.


def summarize(rows):
    total = len(rows)
    paused = [r for r in rows if r['why']!='solved']
    resolvable = [r for r in rows if r['full_success']]
    blocked = [r for r in rows if r['mode']!='open']
    nonempty = [r for r in blocked if r['full_cost']]
    s = dict(tasks=total,pending=len(paused),blocked=len(blocked),blocked_nonempty=len(nonempty),
             baseline_success=len(resolvable),initial_success=total-len(paused),
             false_stop=ratio(sum(r['why']!='solved' for r in resolvable),len(resolvable)),
             baseline_cost=sum(r['full_cost'] for r in rows),initial_cost=sum(r['cost'] for r in rows),
             saved_blocked=1-ratio(sum(r['cost'] for r in blocked),sum(r['full_cost'] for r in blocked)),
             early_nonempty=ratio(sum(r['cost']<r['full_cost'] for r in nonempty),len(nonempty)),
             open_pending=sum(r['mode']=='open' for r in paused))
    events = [e for r in paused for e in r['events']]
    correct = [e for e in events if e['useful']]
    selected = [e for e in events if e['score']>=THRESHOLD]
    tp = sum(e['useful'] for e in selected)
    s.update(events=len(events),useful=len(correct),woken=len(selected),correct_wake=tp,
             precision=ratio(tp,len(selected)),recall=ratio(tp,len(correct)),
             unrelated_wake=mean(e['score']>=THRESHOLD for e in events if e['type']=='irrelevant'),
             partial_wake=mean(e['score']>=THRESHOLD for e in events if e['type']=='partial'))
    for tag in ('one','two','open'):
        group = [r for r in paused if r['mode']==tag]
        s[tag+'_n'] = len(group)
        for field in ('same','random','all','cold'):
            s[tag+'_'+field] = ratio(sum(r[field][0] for r in group),len(group))
    for tag in ('irrelevant','partial','relevant'):
        group = [e for e in events if e['type']==tag]
        s[tag+'_n'] = len(group)
        s[tag+'_solve'] = ratio(sum(e['warm'][0] for e in group),len(group))
    # Independent one-update interventions: no pooling of duplicate successes.
    for label,group,key in [('restart',events,'cold'),('resume',events,'warm'),('policy',selected,'warm')]:
        s[label+'_cost'] = sum(e[key][1] for e in group)
        s[label+'_solved'] = sum(e[key][0] for e in group)
        s[label+'_new'] = sum(e[key][0] for e in group if e['type']=='relevant')
    return s


def curriculum(rows):
    # Buy one library rule per batch. Different episodes can lack different
    # rules; updates affect only the episodes for which the rule is absent.
    out = defaultdict(list)
    for start in range(0,len(rows),32):
        batch = [r for r in rows[start:start+32] if 'events' in r]
        ev = [e for r in batch for e in r['events']]
        gain = [sum(e['useful'] for e in ev if e['id']==k) for k in range(len(LIBRARY))]
        for name,weight in [('predicted',lambda e:e['score']),('frequency',lambda e:1)]:
            priority = [sum(weight(e) for e in ev if e['id']==k) for k in range(len(LIBRARY))]
            out[name].append(gain[max(range(len(LIBRARY)),key=priority.__getitem__)])
        out['uniform'].append(mean(gain))
        out['oracle'].append(max(gain))
    return {'gain_'+k:mean(v) for k,v in out.items()}


def episode(t,stop,wake,seed,idx):
    tried,why = pause(t,stop)
    choices = t.available(())[:LIMIT]
    solved = t.answer in choices
    row = dict(uid=t.uid,mode=t.mode,why=why,cost=len(tried),full_success=solved,
               full_cost=choices.index(t.answer)+1 if solved else len(choices))
    if why=='solved':
        return row,None
    state = pause_state(t,tried,why)
    # Restore a serialized, answer-free checkpoint for all actual decisions.
    session,history = restore_state(json.loads(json.dumps(state)))
    missing = sorted(set(t.needs[t.answer]) & set(t.missing))
    same = resume(session,history,[])
    row.update(tried=list(tried),same=same,random=resume(session,history,[],scramble=seed+idx),
               all=resume(session,history,missing),cold=resume(session,history,missing,True),events=[])
    scores = wake([wake_x(session,history,k) for k in session.events])
    for event,score in zip(session.events,scores):
        warm = resume(session,history,[event])
        cold = resume(session,history,[event],True)
        kind = 'irrelevant' if event not in missing else ('partial' if len(missing)>1 else 'relevant')
        row['events'].append(dict(id=event,score=score,type=kind,warm=warm,cold=cold,
                                  useful=int(bool(missing) and warm[0] and not same[0])))
    return row,state


@torch.no_grad()
def main():
    p = ArgumentParser()
    for k in ('prior','fit','out'):
        p.add_argument('--'+k,type=Path,required=True)
    args = p.parse_args()
    torch.set_num_threads(1)
    args.out.mkdir(parents=True,exist_ok=False)
    meta = json.loads((args.fit/'fit.json').read_text())
    if any(digest(Path(__file__).with_name(f))!=v for f,v in meta['source'].items()):
        raise ValueError('training sources changed')
    results,avg = [],{}
    with gzip.open(args.out/'ledger.jsonl.gz','wt') as log, gzip.open(args.out/'pending.jsonl.gz','wt') as pending:
        for split in ('held','deep'):
            tasks = generate(args.prior,split,TEST)
            for seed in SEEDS:
                stop,wake = (predict(args.fit,meta,h,seed) for h in ('stop','wake'))
                rows = []
                for idx,t in enumerate(tasks):
                    row,state = episode(t,stop,wake,seed,idx)
                    rows.append(row)
                    log.write(json.dumps(dict(seed=seed,**row))+'\n')
                    if state is not None:
                        pending.write(json.dumps(dict(seed=seed,**state))+'\n')
                s = {**summarize(rows),**curriculum(rows)}
                print(split,seed,s['pending'],s['precision'],s['recall'],flush=True)
                results.append(dict(split=split,seed=seed,scores=s))
            group = [r['scores'] for r in results if r['split']==split]
            avg[split] = {k:mean(s[k] for s in group) for k in group[0]}
    report = dict(runs=results,means=avg,threshold=THRESHOLD,limit=LIMIT,retry=RETRY,library=LIBRARY,
                  fit=digest(args.fit/'fit.json'),source=digest(Path(__file__)),
                  ledger=digest(args.out/'ledger.jsonl.gz'),pending=digest(args.out/'pending.jsonl.gz'))
    (args.out/'report.json').write_text(json.dumps(report,allow_nan=False,indent=2))
    print('R9 replay complete')


if __name__=='__main__':
    main()

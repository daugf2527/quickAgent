"""Paired R16 replay. Scoring and interruptions do not expose future observations."""
import gzip
import json
from math import sqrt
from pathlib import Path
from random import Random
from statistics import mean, stdev

import torch
from r15_replay import credit
from r15_train import Value
from r16_interest import Interest, LIMIT, ROUNDS, SCENARIOS, TEST, access, period, scene
from r16_train import args, digest, MODES, net, select, SEEDS

ARMS = ('confirm','r15',*MODES,'misbound')


def load(a):
    meta = json.loads((a.fit/'fit.json').read_text())
    if meta['prior']!=digest(a.prior/'fit.json'):
        raise ValueError('parent')
    for f,h in meta['source'].items():
        if digest(Path(__file__).with_name(f))!=h:
            raise ValueError(f)
    models = {}
    parent = json.loads((a.prior/'fit.json').read_text())
    for directory,rows in ((a.fit,meta['runs']),(a.prior,parent['runs'])):
        for r in rows:
            kind = r.get('arm',r.get('mode'))
            if directory==a.prior and kind!='combined':
                continue
            seed = r['seed']
            path = directory/f'{kind}-{seed}.pt'
            if r['sha']!=digest(path):
                raise ValueError(path)
            model = net() if directory==a.fit else Value(kind)
            model.load_state_dict(torch.load(path,map_location='cpu',weights_only=True))
            models[kind if directory==a.fit else 'r15',seed] = model.eval()
    if len(models)!=15:
        raise ValueError('missing network')
    return models,meta['context']


@torch.inference_mode()
def play(worlds,panels,networks,decay,mode,seed):
    states = [Interest(decay) for _ in worlds]
    order = [Random(seed*1000+i) for i in range(len(worlds))]
    logs = [dict(actions=[],opportunities=0,resumes=0) for w in worlds]
    for t in range(ROUNDS):
        if mode!='confirm':
            x = torch.tensor([[s.row(j,kit) for j,kit in enumerate(w.kits)]
                              for s,w in zip(states,worlds)],dtype=torch.float32)
            if mode=='r15':
                scores = networks[mode,seed](x[...,:19]).tolist()
            else:
                kind = 'bound' if mode=='misbound' else mode
                x = select(x,kind)
                if mode=='misbound':
                    x[...,19:] = x[...,19:].roll(1,dims=1)
                scores = networks[kind,seed](x).squeeze(-1).tolist()
        for i,(s,w,p,log) in enumerate(zip(states,worlds,panels,logs)):
            ms = s.models
            legal = [j for j in p[t] if ms[j].n<LIMIT]
            order[i].shuffle(legal)
            if mode=='confirm':
                j = max(legal,key=lambda k:(bool(ms[k].live) and not ms[k].verified(),ms[k].n))
            else:
                j = max(legal,key=scores[i].__getitem__)
            # First turn back: is the last unfinished lead on this panel resumed?
            if t and p[t]!=p[t-1]:
                recent = max(legal,key=s.last.__getitem__)
                if ms[recent].n and ms[recent].live and not ms[recent].verified():
                    log['opportunities'] += 1
                    log['resumes'] += int(j==recent)
            log['actions'].append(j)
            s.step(j,w.kits[j],w.probes[j][ms[j].n],w.topics[t])
    for i,(log,w) in enumerate(zip(logs,worlds)):
        log.update(index=i,mode=mode,seed=seed,stats=credit(w,log['actions']))
    return logs


def aggregate(rows):
    out = {}
    for m in ARMS:
        group = [r for r in rows if r['mode']==m]
        stats = {k:mean(r['stats'][k] for r in group) if group[0]['stats'][k] is not None else None
                 for k in group[0]['stats']}
        for k in ('opportunities','resumes'):
            stats[k] = sum(r[k] for r in group)
        stats['per_seed'] = [mean(r['stats']['true'] for r in group if r['seed']==s) for s in SEEDS]
        out[m] = stats
    # Independent units are worlds, not seeds or time steps.
    pairs = {}
    for m in ARMS:
        if m=='bound':
            continue
        d = [mean((1 if r['mode']=='bound' else -1)*r['stats']['true'] for r in rows
                  if r['index']==i and r['mode'] in (m,'bound'))*2 for i in range(TEST)]
        delta = mean(d)
        radius = 1.96*stdev(d)/sqrt(len(d))
        pairs[m] = [delta,delta-radius,delta+radius]
    return dict(scores=out,paired=pairs)


def main():
    a = args(True)
    a.out.mkdir(exist_ok=False)
    networks,decay = load(a)
    ledger = a.out/'ledger.jsonl.gz'
    results = {}
    with gzip.open(ledger,'wt') as f:
        for name in SCENARIOS:
            worlds = [scene(name,i) for i in range(TEST)]
            panels = [access(i,period(name)) for i in range(TEST)]
            rows = []
            for seed in SEEDS:
                for m in ARMS:
                    rows.extend(play(worlds,panels,networks,decay,m,seed))
            for r in rows:
                f.write(json.dumps(dict(scenario=name,**r))+'\n')
            results[name] = aggregate(rows)
            print(name, [round(v['true'],3) for v in results[name]['scores'].values()])
    report = dict(source=digest(Path(__file__)),fit=digest(a.fit/'fit.json'),ledger=digest(ledger),
                  arms=ARMS,worlds=TEST,splits=results)
    (a.out/'report.json').write_text(json.dumps(report,indent=2,allow_nan=False))
    print('R16 replayed')


if __name__=='__main__':
    main()

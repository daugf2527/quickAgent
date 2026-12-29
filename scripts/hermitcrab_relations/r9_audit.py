"""Audit R9 via signed words. Replay an additional randomized knowledge stream."""
from argparse import ArgumentParser
from dataclasses import replace
from pathlib import Path
from random import Random
from statistics import mean
import gzip
import json

import torch

from r8_audit import key
from r8_expr import expression, reveal
from r8_train import digest
from r9_memory import (generate, allowed, required, restore_state, wake_x, LIMIT, RETRY)
from r9_replay import predict, episode, resume, summarize, curriculum
from r9_train import SEEDS, TEST, THRESHOLD


def require(ok):
    if not ok:
        raise ValueError('R9 replay mismatch')


def verify(q,move):
    i,j,alt = move
    a,b = q[0][i],q[1][j]
    def expose(branch,flag):
        parts = reveal(branch,flag)
        require(key(expression(branch)) == key(parts[0] if len(parts)==1 else ('+',*parts)))
        return {key(t) for t in parts}
    return bool(expose(a,0) & expose(b,alt))


def verify_result(t,tried,event,result,cold=False):
    ok,cost,acts = result
    locked = set(t.missing)-set(event)
    prefix = len(t.prefix) if cold else 0
    require(cost==len(acts)+prefix and cost<=RETRY)
    available = [i for i,r in enumerate(t.needs) if (cold or i not in tried) and not locked.intersection(r)]
    expected = available[:RETRY-prefix]
    got = t.answer in expected
    if got:
        expected = expected[:expected.index(t.answer)+1]
    require(acts==expected and ok==got)


def stream(t,tried,order,wake,mode):
    # No correct answer, episode type, target rule or future event enters here.
    cost = attempts = 0
    for offset,event in enumerate(order,1):
        take = mode!='policy' or wake([wake_x(t,tried,event)])[0]>=THRESHOLD
        if take:
            attempts += 1
            success,spent,visited = resume(t,tried,[event],restart=mode=='cold')
            cost += spent
            if success:
                return dict(hit=1,cost=cost,calls=attempts,at=offset)
            if mode!='cold':
                tried += tuple(visited)
        t = replace(t, missing=tuple(e for e in t.missing if e!=event))
    return dict(hit=0,cost=cost,calls=attempts,at=0)


def stream_summary(rows):
    out = {}
    for mode in ('policy','warm','cold'):
        out[mode] = dict(n=len(rows),solved=sum(r[mode]['hit'] for r in rows),
                         cost=sum(r[mode]['cost'] for r in rows),calls=sum(r[mode]['calls'] for r in rows))
        for k in ('open','one','two'):
            subset = [r for r in rows if r['kind']==k]
            out[mode][k] = mean(r[mode]['hit'] for r in subset) if subset else None
    return out


@torch.no_grad()
def main():
    p = ArgumentParser()
    for k in ('prior','fit','out'):
        p.add_argument('--'+k,required=True,type=Path)
    args = p.parse_args()
    torch.set_num_threads(1)
    report = json.loads((args.out/'report.json').read_text())
    meta = json.loads((args.fit/'fit.json').read_text())
    require(report['fit']==digest(args.fit/'fit.json'))
    require(report['source']==digest(Path(__file__).with_name('r9_replay.py')))
    for k in ('ledger','pending'):
        require(report[k]==digest(args.out/(k+'.jsonl.gz')))
    rows = []
    prefix = actions = interventions = episodes = 0
    with gzip.open(args.out/'pending.jsonl.gz','rt') as states, gzip.open(args.out/'ledger.jsonl.gz','rt') as ledger, \
            gzip.open(args.out/'stream.jsonl.gz','wt') as stream_out:
        for split in ('held','deep'):
            tasks = generate(args.prior,split,TEST)
            for t in tasks:
                winners = [i for i,m in enumerate(t.moves) if verify(t.q,m)]
                require(winners==[t.answer])
                actions += len(t.moves)
                for sub,proof in t.prefix:
                    require(allowed(required(sub,proof),t.missing) and verify(sub,proof))
                    prefix += 1
            for seed in SEEDS:
                stop,wake = (predict(args.fit,meta,k,seed) for k in ('stop','wake'))
                traces,streams = [],[]
                for idx,t in enumerate(tasks):
                    record = json.loads(next(ledger))
                    require(record.pop('seed')==seed)
                    replay,state = episode(t,stop,wake,seed,idx)
                    require(replay==record)
                    traces.append(record)
                    if not state:
                        continue
                    raw = json.loads(next(states))
                    require(raw.pop('seed')==seed and raw==json.loads(json.dumps(state)))
                    require('answer' not in raw and 'mode' not in raw)
                    restored,tried = restore_state(raw)
                    require(restored.answer==-1 and restored.needs==t.needs)
                    episodes += 1
                    for e in record['events']:
                        verify_result(t,tried,[e['id']],e['warm'])
                        verify_result(t,tried,[e['id']],e['cold'],True)
                        interventions += 1
                    verify_result(t,tried,[],record['same'])
                    missing = set(t.missing).intersection(t.needs[t.answer])
                    verify_result(t,tried,missing,record['all'])
                    verify_result(t,tried,missing,record['cold'],True)
                    order = list(t.events)
                    Random(97777+idx).shuffle(order)
                    result = dict(uid=t.uid,kind=t.mode,seed=seed,order=order)
                    for mode in ('policy','warm','cold'):
                        cur = stream(restored,tried,order,wake,mode)
                        require(not cur['hit'] or missing.issubset(order[:cur['at']]))
                        result[mode] = cur
                    streams.append(result)
                    stream_out.write(json.dumps(result)+'\n')
                r = next(r for r in report['runs'] if r['split']==split and r['seed']==seed)
                require(r['scores']=={**summarize(traces),**curriculum(traces)})
                rows.append(dict(seed=seed,split=split,scores=stream_summary(streams)))
                print('verified',split,seed,len(streams),flush=True)
        require(not states.readline() and not ledger.readline())
    audit = dict(report=digest(args.out/'report.json'),source=digest(Path(__file__)),
                 stream=digest(args.out/'stream.jsonl.gz'),prefix=prefix,actions=actions,episodes=episodes,
                 interventions=interventions,stream_runs=rows)
    (args.out/'audit.json').write_text(json.dumps(audit,indent=2,allow_nan=False))
    print('R9 verified',episodes,interventions)


if __name__=='__main__':
    main()

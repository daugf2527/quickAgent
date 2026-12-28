"""R10. Same paused proof, four knowledge arrivals and lifetime verification cap for each arm."""
from argparse import ArgumentParser
from collections import Counter, defaultdict
from dataclasses import replace
from pathlib import Path
import gzip
import json

import torch

from r8_train import digest
from r9_memory import check, wake_x, LIMIT, pause_state, restore_state
from r9_replay import pause
from r9_train import SEEDS, THRESHOLD
from r10_cases import ACTIONS, QUOTA, CAP, build, observe, teachers, ranker, rerank, reindex
from r10_train import MODES, TEST, net

ARMS = ('r9','normalize','periodic','rewrite','blind','preview','guard')


def load_heads(folder,info,seed):
    heads = {}
    for mode in MODES:
        path = folder/f'{mode}-{seed}.pt'
        expected = next(r['sha'] for r in info['runs'] if (r['mode'],r['seed'])==(mode,seed))
        if digest(path)!=expected:
            raise ValueError(path)
        state = torch.load(path,map_location='cpu',weights_only=True)
        model = net(len(state['mu'])).eval()
        model.load_state_dict(state['model'])
        heads[mode] = model,state['mu'],state['std']
    return heads


@torch.no_grad()
def decisions(t,alt,tried,heads):
    result = dict(r9='wait',normalize='wait',periodic='continue',rewrite='review')
    for name,(model,mu,std) in heads.items():
        x = torch.tensor(observe(t,alt,tried,preview=name=='preview'),dtype=torch.float32)
        logits = model(((x-mu)/std).clamp(-8,8))
        result[name] = ACTIONS[logits.argmax().item()]
    result['guard'] = result['preview']
    return result


def run(t,alt,history,wake,arm,choice):
    # Indices in the ledger are ALWAYS in the original representation. The
    # graph is immutable; consumed actions remain consumed across all views.
    reverse = reindex(alt,t,range(len(t.moves)))
    used = list(history)
    trace = []
    def attempt(tick,case,version,prob=None):
        view = case is alt
        ids = reindex(t,alt,used) if view else tuple(used)
        trial = dict(tick=tick,normalized=view,prob=prob,checked=[])
        trace.append(trial)
        if prob is not None and prob<THRESHOLD:
            return False
        remaining = CAP-(len(used)-len(history))
        for j in version.available(ids)[:min(QUOTA,remaining)]:
            idx = reverse[j] if view else j
            used.append(idx)
            trial['checked'].append(idx)
            if check(version.q,version.moves[j],version.missing):
                return True
        return False

    solved = -1
    if choice!='wait':
        case = alt if choice=='review' else t
        # Tick zero = continue, one = a later review before any new evidence.
        tick = int(choice=='review')
        if attempt(tick,case,case):
            solved = tick
    case = t if arm=='r9' else alt
    for i,event in enumerate(t.events):
        if solved>=0 or len(used)-len(history)>=CAP:
            break
        before = replace(case,missing=t.events[i:])
        ids = reindex(t,case,used)
        score = wake([wake_x(before,ids,event)])[0]
        if attempt(i+2,case,replace(before,missing=t.events[i+1:]),score):
            solved = i+2
    # One scheduled sweep after the stream. No extra credits, no answer access.
    if arm=='guard' and solved<0 and len(used)-len(history)<CAP:
        if attempt(6,alt,replace(alt,missing=())):
            solved = 6
    return dict(route=choice,at=solved,spent=len(used)-len(history),trace=trace)


def replay(orig,alt,view,seed,stop,wake,heads,rank):
    tried,why = pause(orig,stop)
    row = dict(uid=orig.uid,view=view,seed=seed,why=why,initial=list(tried),arms={})
    if why!='solved':
        state = pause_state(orig,tried,why)
        t,history = restore_state(json.loads(json.dumps(state)))
        other = rerank(t,rank)
        if other.scores!=alt.scores or other.moves!=alt.moves:
            raise ValueError('reconstructed ranking mismatch')
        choices = decisions(t,other,history,heads)
        for arm in ARMS:
            row['arms'][arm] = run(t,other,history,wake,arm,choices[arm])
    # These fields are for offline scoring only, after all actions are final.
    row['gap'] = orig.mode
    row['recoverable'] = orig.answer in orig.available(())[:LIMIT]
    return row


def summarize(rows):
    result = dict(n=len(rows),initial=sum(r['why']=='solved' for r in rows),arms={})
    pending = [r for r in rows if r['arms']]
    result.update(pending=len(pending),open_pending=sum(r['gap']=='open' for r in pending),
                  recoverable=sum(r['recoverable'] for r in rows),
                  false_stops=sum(r['recoverable'] for r in pending),
                  initial_cost=sum(len(r['initial']) for r in rows))
    for arm in ARMS:
        counts = Counter()
        for r in pending:
            v = r['arms'][arm]
            early = v['at'] in (0,1)
            counts[v['route']] += 1
            counts['rescued'] += early
            counts['corrected'] += early and r['recoverable']
            counts['solved'] += v['at']>=0
            counts['sweep'] += v['at']==6
            counts['events'] += 2<=v['at']<=5
            counts['cost'] += v['spent']
            counts['wasted'] += sum(len(z['checked']) for z in v['trace'] if z['tick']<2 and r['gap']!='open')
            counts['two_solved'] += v['at']>=0 and r['gap']=='two'
            counts['two'] += r['gap']=='two'
        result['arms'][arm] = dict(counts)
    return result


def main():
    p = ArgumentParser()
    for k in ('prior','prev','fit','out'):
        p.add_argument('--'+k,type=Path,required=True)
    a = p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    torch.set_num_threads(1)
    meta = json.loads((a.fit/'fit.json').read_text())
    groups = defaultdict(list)
    rank = ranker(a.prior)
    with gzip.open(a.out/'ledger.jsonl.gz','wt',encoding='utf8') as log:
        for split in ('novel10','deeper10'):
            tasks = build(a.prior,split,TEST)
            for seed in SEEDS:
                stop,wake = teachers(a.prev,seed)
                heads = load_heads(a.fit,meta,seed)
                for t,alt,view in tasks:
                    r = replay(t,alt,view,seed,stop,wake,heads,rank)
                    groups[split+'/'+view].append(r)
                    log.write(json.dumps(r,separators=(',',':'),allow_nan=False)+'\n')
                print('evaluated',split,seed,flush=True)
    report = dict(scores={k:summarize(v) for k,v in groups.items()},test=TEST,
                  ledger=digest(a.out/'ledger.jsonl.gz'),source=digest(Path(__file__)),fit=digest(a.fit/'fit.json'))
    (a.out/'report.json').write_text(json.dumps(report,indent=2,allow_nan=False))
    print('R10 replay complete')


if __name__=='__main__':
    main()

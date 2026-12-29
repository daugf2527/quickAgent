"""R10: paired representations and a stable action namespace for suspended R9 proofs."""
from dataclasses import replace
from pathlib import Path
import json

import torch

from r8_expr import mul, pair_features
from r8_search import fetch, regroup
from r8_train import digest
from r9_memory import LEVELS9, generate, stop_x, restore_state, pause_state
from r9_replay import predict

SPLITS = {'learn10': (101017,4,0), 'novel10': (102001,4,0), 'deeper10': (103043,6,2)}
PREV_SHA = 'a37fe04dafb00343910468357128320bf2584bf129bd5752934c676fc132e52f'
ACTIONS = ('continue','review','wait')
QUOTA = 4
CAP = 8


def teachers(prev,seed):
    if digest(prev/'fit.json')!=PREV_SHA:
        raise ValueError('R9 manifest mismatch')
    info = json.loads((prev/'fit.json').read_text())
    return tuple(predict(prev,info,h,seed) for h in ('stop','wake'))


def wrap(q):
    # Inject the same three-letter product in both panels, with opposite
    # bracketing. This also works when a binding already contains a subtree.
    def rec(t,side):
        if t is None:
            return None
        if isinstance(t,str):
            x,y,z = [t+c for c in 'xyz']
            return mul(x,mul(y,z)) if side else mul(mul(x,y),z)
        return t[0],rec(t[1],side),rec(t[2],side)
    return tuple([b[:3]+tuple(rec(v,side) for v in b[3:]) for b in panel] for side,panel in enumerate(q))


def reorder(t,q,scores,view):
    order = sorted(range(len(scores)),key=lambda i:-scores[i])
    pick = lambda rows: [rows[i] for i in order]
    return replace(t,uid=t.uid+'/'+view,q=q,moves=pick(t.moves),needs=pick(t.needs),scores=pick(scores),
                   answer=order.index(t.answer) if t.answer>=0 else -1)


def score(net,q,moves):
    features = [pair_features(q[0][i],q[1][j])+[k] for i,j,k in moves]
    return net(torch.tensor(features,dtype=torch.float32)).flatten().tolist()


def ranker(prior):
    return fetch(prior,json.loads((prior/'fit.json').read_text()),'global',8101)


@torch.no_grad()
def rerank(t,net):
    # Preserve R9's per-action score noise. Neither probe sees the answer.
    q = regroup((*t.q,0,0))[:2]
    if q==t.q:
        return t
    before,after = score(net,t.q,t.moves),score(net,q,t.moves)
    delta = [v+(b-a) for v,a,b in zip(t.scores,before,after)]
    return replace(reorder(t,q,delta,'probe'),uid=t.uid)


@torch.no_grad()
def build(prior,split,n):
    # R9 generates cases by name. Register a run-local split, then restore it.
    if split in SPLITS:
        if split in LEVELS9:
            raise RuntimeError('split name collision')
        LEVELS9[split] = SPLITS[split]
    try:
        source = generate(prior,split,n)
    finally:
        if split in SPLITS:
            del LEVELS9[split]
    net = ranker(prior)
    rows = []
    for t in source:
        plain = replace(t,uid=t.uid+'/plain')
        rows.append((plain,rerank(plain,net),'plain'))
        if split not in SPLITS:
            continue
        q = wrap(t.q)
        before,after = score(net,t.q,t.moves),score(net,q,t.moves)
        s = [v+(b-a) for v,a,b in zip(t.scores,before,after)]
        hidden = reorder(t,q,s,'hidden')
        rows.append((hidden,rerank(hidden,net),'hidden'))
    return rows


def reindex(t,alt,tried):
    lookup = {m:i for i,m in enumerate(alt.moves)}
    return tuple(lookup[t.moves[i]] for i in tried)


def observe(t,alt,tried,preview=True):
    base = stop_x(t,tried)
    # Local syntax cue, also available to the blind control. Never expose view name.
    def nesting(z):
        if not isinstance(z,tuple):
            return 0
        return int(z[0]=='*' and isinstance(z[2],tuple) and z[2][0]=='*')+nesting(z[1])+nesting(z[2])
    count = sum(nesting(z) for panel in t.q for b in panel for z in b[3:])
    base += [min(1.,count/len(t.moves))]
    if not preview:
        return base+[0.]*(len(base)+1)
    visited = reindex(t,alt,tried)
    first = t.available(tried)[:QUOTA]
    second = alt.available(visited)[:QUOTA]
    a = {t.moves[i] for i in first}
    b = {alt.moves[i] for i in second}
    return base+stop_x(alt,visited)+[len(a&b)/QUOTA,float(first and t.moves[first[0]]==alt.moves[second[0]] or False)]


def target(t,alt,tried):
    # Offline teacher only. Prefer the cheaper original form on tied costs.
    def cost(state,history):
        order = state.available(history)[:QUOTA]
        return order.index(state.answer)+1 if state.answer in order else QUOTA+1
    x,y = cost(t,tried),cost(alt,reindex(t,alt,tried))
    if min(x,y)>QUOTA:
        return 2
    return int(y<x)


def restored(t,history,reason):
    payload = pause_state(t,history,reason)
    return restore_state(json.loads(json.dumps(payload)))

"""R9: a versioned library of legal R8 rewrite operators and unfinished proofs.

An episode requires several verified subgoals AND a final hidden cancellation.
The prefix is a collection of solved subgoals, not a hint to the final target.
Only the simulator and training label builder may inspect the answer index.
"""
from dataclasses import dataclass
from pathlib import Path
from random import Random
import json
import math

from r8_expr import expression, exact_actions, pair_features, poly, reveal, sample, show

LEVELS9 = {'train': (90167,4,0), 'held': (91283,4,0), 'deep': (92381,6,2)}
FAMILIES = ('outer','inner','factor','associate','bridge0','bridge1')
LIBRARY = tuple(k+side for k in FAMILIES for side in (':left',':right'))
PIN = 'ecac63a164a1f9ff5e25a6cc1881d70e2a33757a931701d637a30f7bda2e536b'
LIMIT = 6
RETRY = 4


def skill(branch, alt=0):
    kind,flip = branch[:2]
    k = kind+str(alt) if kind=='bridge' else kind
    return 2*FAMILIES.index(k)+flip


def required(q, action):
    i,j,alt = action
    return (skill(q[0][i]),skill(q[1][j],alt))


def allowed(need, missing):
    return not any(k in missing for k in need)


def check(q, action, missing):
    if not allowed(required(q,action), missing):
        raise ValueError('attempted an unavailable rewrite')
    i,j,alt = action
    def rewrite(branch, choice):
        terms = reveal(branch,choice)
        target = terms[0] if len(terms)==1 else ('+',*terms)
        if poly(expression(branch)) != poly(target):
            raise RuntimeError('identity not preserved')
        return [poly(t) for t in terms]
    left = rewrite(q[0][i],0)
    right = rewrite(q[1][j],alt)
    return any(t in right for t in left)


def make_puzzle(rng, name, n, depth):
    for _ in range(100):
        q = sample(rng,name,n,depth)
        if q and len(list(exact_actions(*q[:2])))==1:
            return q[:2]
    raise RuntimeError('sampling failed')


@dataclass
class Case:
    uid: str
    mode: str
    prefix: list
    q: tuple
    moves: list
    needs: list
    scores: list
    missing: tuple
    answer: int

    @property
    def events(self):
        return self.missing

    def available(self, tried, event=None):
        locked = set(self.missing)-{event}
        return [i for i,need in enumerate(self.needs) if i not in tried and allowed(need,locked)]


def generate(prior, split, count):
    import torch
    from r8_train import actions,digest
    from r8_search import fetch
    if digest(prior/'global-8101.pt')!=PIN:
        raise ValueError('wrong parent ranker')
    net = fetch(prior,json.loads((prior/'fit.json').read_text()),'global',8101)
    seed,n,depth = LEVELS9[split]
    rng = Random(seed)
    cases = []
    for idx in range(count):
        q = make_puzzle(rng,'r9_'+split,n,depth)
        moves = list(actions(*q))
        rng.shuffle(moves)
        features = [pair_features(q[0][i],q[1][j])+[alt] for i,j,alt in moves]
        with torch.no_grad():
            weights = net(torch.tensor(features,dtype=torch.float32)).flatten().tolist()
        # Controlled ranking noise produces difficult-but-solvable retries as well
        # as genuinely blocked cases. No correct-action bit enters the scores.
        sd = rng.choice((0.,3.,7.,12.))
        values = [v+rng.gauss(0,sd) for v in weights]
        order = sorted(range(len(moves)),key=lambda i:-values[i])
        moves = [moves[i] for i in order]
        values = [values[i] for i in order]
        needs = [required(q,a) for a in moves]
        answer = moves.index(next(exact_actions(*q)))
        a,b = needs[answer]
        mode = ('open','one','one','two')[idx%4]
        forced = {'one':[rng.choice((a,b))],'two':[a,b],'open':[]}[mode]
        # Draw four missing tags, conditioned only on the assigned intervention.
        other = [i for i in range(len(LIBRARY)) if i not in (a,b)]
        # Every certificate needs an expansion; a library lacking all four
        # expansion variants cannot have a nonempty solved prefix.
        for _ in range(100):
            missing = forced+rng.sample(other,4-len(forced))
            if set(missing) != set(range(4)):
                break
        else:
            raise RuntimeError('empty expansion library')
        rng.shuffle(missing)
        # Prefix certificates must be executable under the SAME restricted
        # library. From-scratch cost counts rechecking, not rediscovering them.
        prefix = []
        for _ in range(rng.randint(1,3)):
            for trial in range(200):
                sub = make_puzzle(rng,'prefix_'+split,2,0)
                proof = next(exact_actions(*sub))
                if allowed(required(sub,proof),missing):
                    break
            else:
                raise ValueError('no legal prefix')
            if not check(sub,proof,missing):
                raise ValueError('bad prefix')
            prefix.append((sub,proof))
        cases.append(Case(f'{split}-{idx}',mode,prefix,q,moves,needs,values,tuple(missing),answer))
    return cases


def checkpoint(t, steps):
    tried = t.available(())[:steps]
    return tuple(tried)


def stats(t, ids):
    n = len(t.moves)
    first = ids[0] if ids else n
    score = t.scores[first] if ids else -60.
    return [len(ids)/n, float(bool(ids)), min(1.,first/8), score/40,
            min(2.,(t.scores[0]-score)/30), sum(math.exp((t.scores[i]-t.scores[0])/4) for i in ids)/n]


def stop_x(t,tried):
    opened = t.available(tried)
    locked = [i for i in range(len(t.moves)) if i not in opened and i not in tried]
    return stats(t,opened)+stats(t,locked)+stats(t,tried)+[len(tried)/LIMIT]


def wake_x(t,tried,event):
    before = t.available(tried)
    after = t.available(tried,event)
    delta = [i for i in after if i not in before]
    partial = [i for i,p in enumerate(t.needs) if event in p and i not in after and i not in tried]
    return stop_x(t,tried)+stats(t,delta)+stats(t,partial)


def pause_state(t,tried,reason):
    return dict(uid=t.uid,version=0,missing=list(t.missing),prefix=t.prefix,problem=t.q,
                moves=t.moves,scores=t.scores,tried=list(tried),reason=reason,
                frontier=t.available(tried),blocked=[i for i in range(len(t.moves)) if not allowed(t.needs[i],t.missing)])


def restore_state(state):
    # No oracle answer or condition label is serialized. The external judge
    # supplies feedback through check(), with the current library version.
    def frozen(x):
        return tuple(map(frozen,x)) if isinstance(x,(tuple,list)) else x
    if state['version']!=0:
        raise ValueError('unexpected knowledge version')
    q = frozen(state['problem'])
    moves = list(frozen(state['moves']))
    t = Case(state['uid'],'unknown',list(frozen(state['prefix'])),q,moves,[required(q,m) for m in moves],
             state['scores'],tuple(state['missing']),-1)
    tried = tuple(state['tried'])
    if t.available(tried)!=state['frontier'] or tried!=checkpoint(t,len(tried)):
        raise ValueError('invalid frontier')
    return t,tried

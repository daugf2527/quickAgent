"""R11: infer one class-wide lesson from unresolved support tasks, not the transfer set."""
from collections import Counter
from random import Random
from math import exp
import torch
from r8_expr import pair_features, mul, walk, exact_actions
from r8_train import actions
from r9_memory import make_puzzle
from r10_cases import ranker
from r11_teacher import LHS, parse, match, subst, rewrite

# Generator is independent of teacher replies, including during evaluation.
PATTERNS = tuple(map(parse,LHS))
TARGETS = tuple(map(parse,('B+A','A*B+A*C','A*C+B*C','A-B-C')))
SPLITS = {'learn':(110317,4,0), 'held':(111167,4,0), 'deep':(112303,6,2), 'shift':(113011,5,1)}
SUPPORT = 12
TRANSFER = 12
TRAIN = 256
TEST = 48


def make_case(rng,tag,n,depth,focus):
    q = make_puzzle(rng,tag,n,depth)
    symbols = sorted({z for p in q for b in p for z in b[3:] if z is not None},key=str)
    # Frequent bindings are more likely to need the lesson, whereas distractors
    # use other rewrites. Transformations are selected without the solution ID.
    counts = Counter(z for p in q for b in p for z in b[3:])
    decoration = {}
    for z in symbols:
        topic = focus if rng.random() < (.82 if counts[z]>=n else .21) else rng.randrange(4)
        if rng.random()<.17:
            topic = None
        decoration[z] = (topic,rng.random()<.40)
    def decorate(z,side):
        if z is None:
            return None
        topic,bracket = decoration[z]
        symbol = lambda suffix: rename(z,suffix)
        a,b,c = [symbol(s) for s in 'abc']
        if bracket:
            u,v = symbol('u'),symbol('v')
            a = mul(a,mul(u,v)) if side else mul(mul(a,u),v)
        if topic is None:
            return a
        return subst((TARGETS if side else PATTERNS)[topic],dict(A=a,B=b,C=c))
    return tuple([b[:3]+tuple(decorate(z,i) for z in b[3:]) for b in p] for i,p in enumerate(q))


def rename(z,suffix):
    return z+suffix if isinstance(z,str) else (z[0],rename(z[1],suffix),rename(z[2],suffix))


def flatten_mul(t):
    if t is None or isinstance(t,str):
        return t
    op,a,b = t
    a,b = flatten_mul(a),flatten_mul(b)
    while op=='*' and isinstance(b,tuple) and b[0]=='*':
        a,b = mul(a,b[1]),b[2]
    return op,a,b


def transform(q,rule=None):
    # Rewrite only the left bindings, then canonicalize multiplication on both sides.
    def change(z,i):
        return flatten_mul(rewrite(z,rule) if i==0 and rule else z)
    return tuple([b[:3]+tuple(change(z,i) for z in b[3:]) for b in p] for i,p in enumerate(q))


def candidates(q):
    return [pair_features(q[0][i],q[1][j])+[k] for i,j,k in actions(*q)]


@torch.no_grad()
def ranks(net,views):
    batch = [candidates(v) for v in views]
    scores = net(torch.tensor(batch,dtype=torch.float32)).squeeze(-1).tolist()
    return [sorted(range(len(s)),key=lambda k:-s[k]) for s in scores],scores


def leaves(t):
    return frozenset(z for z,_ in walk(t) if isinstance(z,str))


def evidence(q,order):
    # Each row is a potential lesson. No RHS, experiment outcome, direction
    # label, solved index or lesson frequency prior is an input to this function.
    left,right = q
    moves = list(actions(*q))
    rows = []
    for pattern in PATTERNS:
        rows.append([sum(match(z,pattern) is not None for b in left for z in b[3:] if z is not None)])
        for top in (1,4,len(moves)):
            hits = [0]*4
            for idx in order[:top]:
                i,j,_ = moves[idx]
                targets = [leaves(z) if z is not None else set() for z in right[j][3:]]
                for pos,z in enumerate(left[i][3:]):
                    if z is None or match(z,pattern) is None:
                        continue
                    atoms = leaves(z)
                    hits[0] += 1
                    hits[1] += atoms in targets
                    hits[2] += atoms==targets[pos]
                    hits[3] += pos<3 and atoms in targets
            rows[-1].extend(h/top for h in hits)
    return rows


def make_batch(net,split,idx):
    seed,n,depth = SPLITS[split]
    rng = Random(seed+idx*1009)
    topic = rng.randrange(4)
    batch = []
    for j in range(SUPPORT+TRANSFER):
        focus = (topic+1)%4 if split=='shift' and j>=SUPPORT else topic
        tag = f'{split}_{idx}_{j}'
        q = make_case(rng,tag,n,depth,focus)
        batch.append(q)
    return batch


def prepare(net,q):
    order,_ = ranks(net,[q,transform(q)])
    initial = [order[0][0]]
    initial.append(next(k for k in order[1] if k not in initial))
    return initial,order[1],order[0]


def labels(q):
    moves = list(actions(*q))
    return {moves.index(hit) for hit in exact_actions(*q)}


def retry(order,tried):
    return [k for k in order if k not in tried][:2]


def training(net,rules):
    for idx in range(TRAIN):
        for q in make_batch(net,'learn',idx):
            initial,order,_ = prepare(net,q)
            truth = labels(q)
            if truth.intersection(initial):
                continue
            x = evidence(q,order)
            after,_ = ranks(net,[transform(q,k) for k in rules])
            base = bool(truth.intersection(retry(order,initial)))
            gain = [int(bool(truth.intersection(retry(o,initial))))-int(base) for o in after]
            yield x,gain

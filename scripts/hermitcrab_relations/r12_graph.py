"""R12 restricted curriculum: certify and reuse nested, non-commuting rewrite recipes."""
from collections import Counter
from dataclasses import dataclass
from functools import lru_cache
from random import Random

from r11_teacher import subst

SPLITS = {'train':171111,'mixed':172021,'diamond':173021,'long':174023,'shift':175013}
SUPPORT, QUERY = 32, 48
TRAIN, TEST = 1536, 160


def bits(mask):
    while mask:
        bit = mask & -mask
        yield bit.bit_length()-1
        mask ^= bit


def available(needs,known):
    return [i for i,p in enumerate(needs) if not (known >> i & 1) and not p & ~known]


def compile_one(recipe,registry):
    # Each successful lesson yields a standalone macro. Removing a parent later
    # does not delete previously compiled descendants. No raw-rule fallback.
    op,parents = recipe
    if any(i not in registry for i in parents):
        return None
    return op,tuple(registry[i] for i in parents)


def discover(recipes):
    # Disposable sandbox: a compiler success bit, never the resulting macro,
    # leaves each leave-one-out experiment. No graph supplied to the policy.
    full = dict.fromkeys(range(len(recipes)),True)
    graph = []
    for i,r in enumerate(recipes):
        missing = 0
        for j in full:
            if i!=j and compile_one(r,{k:True for k in full if k not in (i,j)}) is None:
                missing |= 1<<j
        graph.append(missing)
    return tuple(graph)


def instantiate(program,library,tag):
    """Base identities and nested, disjoint invocations composed by +, - or *."""
    op,children = program
    if not children:
        names = {k:tag+k for k in 'ABC'}
        return tuple(subst(side,names) for side in library[op])
    parts = [instantiate(child,library,tag+str(j)) for j,child in enumerate(children)]
    if len(parts)==1:
        parts.append((tag+'D',tag+'D'))
    return tuple((op,a,b) for a,b in zip(*parts))


def closure(graph):
    @lru_cache(None)
    def ancestors(i):
        result = 1<<i
        for j in bits(graph[i]):
            result |= ancestors(j)
        return result
    return tuple(ancestors(i) for i in range(len(graph)))


@dataclass(frozen=True)
class Episode:
    recipes: tuple
    graph: tuple
    budget: int
    old: tuple
    new: tuple
    focus: int
    base: int


def histogram(ids,n):
    counts = Counter(ids)
    return tuple(counts[i] for i in range(n))


def generate(split,idx):
    # Reuse exactly the same support for the diamond/shift counterfactual.
    topology = 'diamond' if split=='shift' else split
    rng = Random(SPLITS[topology]+100003*idx)
    # The only training topology with a designated rare foundation is a chain.
    # Test new dependency motifs, more levels, and a change in demand separately.
    shaped = split not in ('mixed','train') or (split=='train' and idx%2==0)
    n = 13 if split=='long' else 10
    k = 5 if split=='long' else (4 if shaped else rng.choice((3,4)))
    parents = [() for _ in range(4)]
    if shaped:
        if topology=='diamond':
            parents.extend([(0,),(0,),(4,5)])
        else:
            parents.extend([(0,),(4,),(5,)])
            if split=='long':
                parents.append((6,))
    while len(parents)<n:
        # In the controlled zero-gain condition other recipes do not use the
        # foundation; buying even one decoy prevents reaching the focus on time.
        pool = list(range(len(parents))) if not shaped else [1,2,3]+list(range(3+k,len(parents)))
        parents.append(tuple(rng.sample(pool,rng.choice((1,2)))))
    ids = rng.sample(range(n),n)
    primitives = rng.sample(range(4),4)
    recipes = [None]*n
    for i,ps in enumerate(parents):
        op = primitives[i] if not ps else rng.choice('+-*')
        recipes[ids[i]] = (op,tuple(ids[j] for j in ps))
    graph = discover(recipes)
    focus = ids[2+k] if shaped else rng.choice(ids)
    if shaped:
        values = [0.]*n
        values[focus] = rng.randint(17,28)
        for i in [1,2,3]+list(range(3+k,n)):
            values[ids[i]] = rng.randint(1,4)
    else:
        values = [rng.choice((0,1,1,2,4,8,12)) for _ in range(n)]
        values[focus] += 3
    def sample(w,count):
        return histogram(rng.choices(range(n),weights=w,k=count),n)
    old = sample(values,SUPPORT)
    if split=='shift':
        values[focus],values[ids[1]] = values[ids[1]],values[focus]
    return Episode(tuple(recipes),graph,k,old,sample(values,QUERY),focus,ids[0])


def planner(graph,counts):
    @lru_cache(None)
    def best(mask,left):
        if not left:
            return 0
        return max((counts[i]+best(mask | (1<<i),left-1) for i in available(graph,mask)),default=0)
    return best


def features(graph,costs,old,mask,left,i):
    # No ID, motif, query histogram, operator type or teacher value enters x.
    # The last 4x5 entries bucket downstream demand by remaining study cost.
    x = [left/5,mask.bit_count()/5,old[i]/SUPPORT,len(graph)/13]
    groups = [[] for _ in range(5)]
    for j,c in enumerate(costs):
        if j==i or not c & (1<<i) or c.bit_count()==1:
            continue
        d = (c & ~mask).bit_count()
        g = min(d-2,3) if d<=left else 4
        groups[g].append(old[j]/SUPPORT)
    for vals in groups:
        x.extend((len(vals)/len(graph),sum(vals),max(vals,default=0.),float(bool(vals))))
    return x


def supervised(e):
    best = planner(e.graph,e.old)
    costs = closure(e.graph)
    # All reachable states rather than just the optimal path. Labels use old
    # questions only. The target is total undiscounted terminal gain.
    states = {0}
    for left in range(e.budget,0,-1):
        following = set()
        for mask in sorted(states):
            for i in available(e.graph,mask):
                nxt = mask | (1<<i)
                following.add(nxt)
                v = e.old[i]+best(nxt,left-1)
                yield features(e.graph,costs,e.old,mask,left,i), v/SUPPORT
        states = following
    best.cache_clear()

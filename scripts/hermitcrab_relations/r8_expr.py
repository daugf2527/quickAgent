"""R8: proof-checked search for an opposite pair hidden in a nested sum.

A tree is an atom or (op, left, right). Parentheses are retained. Multiplication
is ordered; the free associative algebra is the task's equality definition.
"""
from collections import Counter
from random import Random

LEVELS = {'train': (81031, 4, 0), 'new': (82037, 4, 0),
          'nested': (83047, 4, 2), 'wide': (84053, 8, 2)}
KINDS = ('factor','associate','bridge')


def mul(x,y):
    return ('*',x,y)


def show(t):
    return t if isinstance(t,str) else '('+show(t[1])+t[0]+show(t[2])+')'


def poly(t):
    if isinstance(t,str):
        return {(t,):1}
    op,a,b = t
    x,y = poly(a),poly(b)
    out = Counter()
    if op == '*':
        for i,v in x.items():
            for j,w in y.items():
                out[i+j] += v*w
    else:
        out.update(x)
        for j,w in y.items():
            out[j] += w if op == '+' else -w
    return {k:v for k,v in out.items() if v}


def mirror(t):
    if isinstance(t,str):
        return t
    op,a,b = t
    if op == '*':
        a,b = b,a
    return op,mirror(a),mirror(b)


def expression(branch):
    kind, flip, op, a,b,c,d = branch
    x = (op,a,b)
    if kind == 'outer':
        t = mul(('+',x,d),c)
    elif kind == 'inner':
        t = mul(x,('+',c,d))
    elif kind == 'factor':
        t = (op,mul(a,c),mul(b,c))
    elif kind == 'associate':
        t = mul(a,mul(b,c))
    elif kind == 'bridge':
        t = ('-',mul(a,c),mul(b,d))
    else:
        raise ValueError(kind)
    return mirror(t) if flip else t


def reveal(branch, alternate=False):
    """Return exposed addends. Bridge inserts -bc+bc or -ad+ad."""
    kind, flip, op, a,b,c,d = branch
    x = (op,a,b)
    terms = [mul(x,c)]
    if kind == 'outer':
        terms.append(mul(d,c))
    elif kind == 'inner':
        terms.append(mul(x,d))
    elif kind == 'bridge':
        diff = ('-',c,d)
        terms = [mul(a,diff),mul(x,d)] if alternate else [mul(x,c),mul(b,diff)]
    return [mirror(t) for t in terms] if flip else terms


def example(branch, good):
    parts = reveal(branch)
    if not good:
        _,a,b = parts[0]
        parts[0] = mul(b,a)
    return expression(branch), parts[0] if len(parts)==1 else ('+',*parts)


def hit(l,r,alt=False):
    return bool(set(reveal(l)) & set(reveal(r,alt)))


def solutions(left,right):
    return [(i,j) for i,l in enumerate(left) for j,r in enumerate(right) if hit(l,r) or hit(l,r,True)]


def sample(rng,split,n,depth):
    # Distinct symbols for each split. IDs and target indices never enter features.
    def atom():
        return split+'_'+str(rng.randrange(10000000))
    def block(level):
        if not level:
            return atom()
        return rng.choice('+-*'),block(level-1),block(level-1)
    pool = [block(rng.randint(0,depth)) for _ in range(9)]
    if len(set(pool)) != 9:
        return None
    a,b,c = rng.sample(pool,3)
    kind = rng.choice(KINDS)
    op = {'associate':'*','bridge':'-','factor':rng.choice('+-')}[kind]
    flip = rng.randrange(2)
    # Every branch has near misses with one or two common subtrees. The two
    # panels have no fixed order and only one pair can expose a common addend.
    def branch(side,values,orientation):
        u,v,w = values
        k = rng.choice(('outer','inner')) if side==0 else kind
        d = rng.choice([t for t in pool if t not in values]) if k not in ('associate','factor') else None
        return (k,orientation,op,u,v,w,d)
    panels = []
    for side in (0,1):
        items = [branch(side,(a,b,c),flip)]
        for _ in range(80):
            if len(items)==n:
                break
            values = [a,b,c]
            rng.shuffle(values)
            for pos in rng.sample(range(3),rng.choice((1,1,2))):
                values[pos] = rng.choice([t for t in pool if t not in values])
            item = branch(side,values,rng.randrange(2))
            if item not in items:
                items.append(item)
        if len(items)!=n:
            return None
        answer = items[0]
        rng.shuffle(items)
        panels.append((items,items.index(answer)))
    (left,i),(right,j) = panels
    # Also randomize which bridge construction solves the puzzle by swapping
    # c and d in the *left* target, leaving the right-hand syntax unchanged.
    if kind=='bridge' and rng.random()<.5:
        k,f,o,u,v,_,extra = left[i]
        new_c = right[j][-1]
        if new_c == extra:
            return None
        left[i] = (k,f,o,u,v,new_c,extra)
    if solutions(left,right)!=[(i,j)]:
        return None
    if kind=='bridge' and hit(left[i],right[j]) == hit(left[i],right[j],True):
        return None
    return left,right,i,j


def exact_actions(left,right):
    """All successful actions, including differently bracketed equal terms."""
    targets = [[poly(t) for t in reveal(b)] for b in left]
    for j,branch in enumerate(right):
        for alt in range(1+int(branch[0]=='bridge')):
            terms = [poly(t) for t in reveal(branch,alt)]
            for i,lhs in enumerate(targets):
                if any(t in terms for t in lhs):
                    yield i,j,alt


def make_split(split,count):
    seed,n,depth = LEVELS[split]
    rng = Random(seed)
    out = []
    for _ in range(count*8):
        q = sample(rng,split,n,depth)
        if q:
            left,right,i,j = q
            alt = int(not hit(left[i],right[j]))
            if list(exact_actions(left,right)) == [(i,j,alt)]:
                out.append(q)
        if len(out)==count:
            return out
    raise RuntimeError('generation exhausted')


def walk(t,depth=0):
    yield t,depth
    if not isinstance(t,str):
        yield from walk(t[1],depth+1)
        yield from walk(t[2],depth+1)


def local(branch):
    kind,flip,op,*args = branch
    return [int(kind==k) for k in ('outer','inner',*KINDS)]+[flip]+[int(op==k) for k in '+-*']+[
        sum(1 for _ in walk(t))/7 if t is not None else 0. for t in args]


def pair_features(left,right):
    # Only input-side pattern bindings and whole-subtree identity across brackets.
    # Never construct an output tree or use poly() in the ranker.
    return local(left)+local(right)+[int(a is not None and a==b) for a in left[3:] for b in right[3:]]


def valid_features(x,y):
    # Syntax only: overlap by child location and by depth in the two full trees.
    def paths(t):
        out = []
        def visit(v,path):
            out.append((v,path))
            if not isinstance(v,str):
                visit(v[1],path+'L')
                visit(v[2],path+'R')
        visit(t,'')
        return out
    left,right = paths(x),paths(y)
    f = [int(not isinstance(t,str) and t[0]==op) for t in (x,y) for op in '+-*']
    grid = [0]*64
    for a,p in left:
        for b,q in right:
            if a==b:
                i = min(3,len(p))*2+int(p.startswith('R'))
                j = min(3,len(q))*2+int(q.startswith('R'))
                grid[i*8+j]+=1
    # Relative path on both sides of the rewritten root. This keeps the
    # position of the replaced child visible even below repeated subtrees.
    def address(t, path):
        for direction in path:
            if isinstance(t,str):
                return None
            t = t[1+int(direction=='R')]
        return t
    paths3 = ('L','R','LL','LR','RL','RR','LLL','LLR','LRL','LRR','RLL','RLR','RRL','RRR')
    aa = [address(x,p) for p in paths3]
    bb = [address(y,p) for p in paths3]
    return f+grid+[int(a is not None and a==b) for a in aa for b in bb]

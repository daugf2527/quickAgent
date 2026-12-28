"""Independent signed-word expansion, ranking replay and full identity checks."""
import argparse
from collections import Counter
import gzip
import json
from pathlib import Path
from statistics import mean

from r8_expr import expression, example, reveal, make_split
from r8_search import test_sets, fetch, summarize
from r8_train import digest, actions, SEEDS, MODES, TRAIN


def words(t):
    if isinstance(t,str):
        yield (t,),1
        return
    op,a,b = t
    if op=='*':
        for i,s in words(a):
            for j,u in words(b):
                yield i+j,s*u
    else:
        yield from words(a)
        for j,s in words(b):
            yield j, s if op=='+' else -s


def key(expr):
    bag = Counter()
    for term,sign in words(expr):
        bag[term] += sign
    return tuple(sorted((k,v) for k,v in bag.items() if v))


def verify(puzzle):
    left,right,i,j = puzzle
    def verify_branch(b,alt):
        parts = reveal(b,alt)
        if key(expression(b))!=key(parts[0] if len(parts)==1 else ('+',*parts)):
            raise ValueError('unsound rewrite')
        return {key(t) for t in parts}
    l = [verify_branch(b,False) for b in left]
    r = {(a,alt):verify_branch(b,alt) for a,b in enumerate(right) for alt in range(1+(b[0]=='bridge'))}
    candidates = list(actions(left,right))
    good = [n for n,(a,b,alt) in enumerate(candidates) if l[a] & r[b,alt]]
    if len(good)!=1 or candidates[good[0]][:2]!=(i,j):
        raise ValueError('answer key')
    return good[0],len(candidates)


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--fit',type=Path,required=True)
    p.add_argument('--out',type=Path,required=True)
    args = p.parse_args()
    meta = json.loads((args.fit/'fit.json').read_text())
    report = json.loads((args.out/'report.json').read_text())
    if any(report[k]!=digest(path) for k,path in [('fit',args.fit/'fit.json'),('trace',args.out/'trace.json'),
                                                ('ledger',args.out/'ledger.jsonl.gz')]):
        raise ValueError('hash')
    for mode in ('validity',*MODES):
        for seed in SEEDS:
            fetch(args.fit,meta,mode,seed)
    total = labels = actions_checked = 0
    targets = {}
    for domain,data in [('train',make_split('train',TRAIN)),*test_sets()]:
        for idx,q in enumerate(data):
            target,n = verify(q)
            total += 1
            actions_checked += n
            for b in (q[0][idx%len(q[0])],q[1][idx%len(q[1])]):
                for expected in (False,True):
                    a,c = example(b,expected)
                    if (key(a)==key(c))!=expected:
                        raise ValueError('bad rewrite label')
                    labels += 1
            if domain!='train':
                targets[domain,idx] = target,n,q[1][0][0]
        print('audited',domain,len(data),flush=True)
    rows = {}
    with gzip.open(args.out/'ledger.jsonl.gz','rt') as f:
        for line in f:
            rec = json.loads(line)
            target,n,kind = targets[rec['domain'],rec['index']]
            order = rec['order']
            if sorted(order)!=list(range(n)) or order.index(target)+1!=rec['rank'] or rec['kind']!=kind:
                raise ValueError('rank')
            k = rec['domain'],rec['seed'],rec['mode']
            rows.setdefault(k,[]).append(rec)
    for r in report['runs']:
        if r['mode']!='validity':
            group = rows[r['domain'],r['seed'],r['mode']]
            if sorted(v['index'] for v in group)!=list(range(report['test'])) or summarize(group)!=r['scores']:
                raise ValueError('coverage')
    for group,avg in report['means'].items():
        members = [r['scores'] for r in report['runs'] if r['domain']+'/'+r['mode']==group]
        if len(members)!=len(SEEDS) or any(mean(m[k] for m in members)!=v for k,v in avg.items()):
            raise ValueError('aggregate')
    out = dict(models=len(meta['runs']),puzzles=total,actions=actions_checked,labels=labels,
               rankings=sum(len(v) for v in rows.values()),report=digest(args.out/'report.json'),
               source=digest(Path(__file__)))
    (args.out/'audit.json').write_text(json.dumps(out,indent=2))
    print('R8 audited',out)


if __name__=='__main__':
    main()

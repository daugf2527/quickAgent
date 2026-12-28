"""Build unordered R7-D inputs directly from text, not R7-B role slots."""
from argparse import ArgumentParser
import gzip
import json
from pathlib import Path
from random import Random

import torch

from backbone import digest
from r7_tasks import run
from r7_encode import encode
from r7b_encode import original
from r7d_candidates import extract, holdout, WIDTH

R7B = '8b44b57a78c0a7e3e04a23cf78939274162a1bd13c1b3bce9760b8925446e8b2'


def records(prior, r7b):
    _, corpus = original(prior)
    folder = r7b/'delta'
    if digest(folder/'meta.json') != R7B:
        raise RuntimeError('wrong R7-B')
    info = json.loads((folder/'meta.json').read_text())
    if digest(folder/'fresh.json.gz') != info['fresh']:
        raise RuntimeError('wrong fresh split')
    with gzip.open(folder/'fresh.json.gz','rt',encoding='utf8') as f:
        extra = json.load(f)
    texts, rules, groups = (corpus[k] for k in ('texts','rules','groups'))
    for t,r,g in [(extra['texts'],extra['rules'],extra['groups']), holdout()]:
        n = len(texts)
        if not set(texts).isdisjoint(t):
            raise RuntimeError('holdout overlap')
        for tag, rows in g.items():
            groups[tag] = [(a+n,b+n,y) for a,b,y in rows]
        texts.extend(t)
        rules.extend(r)
    return texts, rules, groups


def index_texts(texts):
    pool = dict.fromkeys(texts)
    pool = {s:i for i,s in enumerate(pool)}
    if len(pool) != len(texts):
        raise ValueError('duplicate row')
    rng = Random(87013)
    indices = []
    for text in texts:
        parts = extract(text)
        rng.shuffle(parts)
        row = [(pool.setdefault(t,len(pool)),pool.setdefault(c,len(pool)),k) for t,c,k in parts]
        indices.append(row + [(-1,-1,-1)]*(WIDTH-len(parts)))
    return list(pool), torch.tensor(indices)


def main():
    p = ArgumentParser()
    for k in ('prior','r7b','root','out'):
        p.add_argument('--'+k,required=True,type=Path)
    args = p.parse_args()
    args.out.mkdir(parents=True,exist_ok=False)
    texts, rules, groups = records(args.prior,args.r7b)
    pool, index = index_texts(texts)
    print('unique strings',len(pool),flush=True)
    vec, info = encode(args.root.resolve(),pool,'cuda')
    with gzip.open(args.out/'corpus.json.gz','wt',encoding='utf8') as f:
        json.dump(dict(texts=texts,rules=rules,groups=groups),f,ensure_ascii=False)
    x = vec[:len(texts)]
    words,cuts,clauses = index.unbind(-1)
    mask = words >= 0
    same = (clauses[:,:,None] == clauses[:,None,:]) & mask[:,:,None] & mask[:,None,:]
    eye = torch.eye(WIDTH,dtype=torch.bool)
    # Only an unordered co-occurrence graph; no absolute clause/order values.
    data = dict(x=x.clone(), pieces=vec[words]*mask[...,None], mask=mask, adj=same & ~eye,
                delta=(x[:,None]-vec[cuts])*mask[...,None],
                gold=torch.tensor([[run(r,i) for i in range(8)] for r in rules]),
                pairs={k:torch.tensor(v) for k,v in groups.items()})
    torch.save(data,args.out/'input.pt')
    names = ['r7d_candidates.py','r7d_data.py','r7_encode.py','r7_tasks.py','r7b_spans.py','backbone.py','r7b_encode.py']
    info.update(texts=len(texts), vectors=len(pool), prior=R7B, sizes={k:len(v) for k,v in groups.items()},
                source={n:digest(Path(__file__).with_name(n)) for n in names},
                corpus=digest(args.out/'corpus.json.gz'),features=digest(args.out/'input.pt'))
    (args.out/'meta.json').write_text(json.dumps(info,indent=2))
    print('encoded R7D',info['texts'])


if __name__ == '__main__':
    main()

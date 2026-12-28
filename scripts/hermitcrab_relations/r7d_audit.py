"""Post-hoc correspondence metrics; role labels are never training inputs."""
import argparse
import gzip
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch

from backbone import digest
from r7_audit import infer, simulate, require, direct_chains
from r7d_candidates import extract, WIDTH
from r7d_train import Align, load, inputs, evaluate, MODES, SEEDS, rate


def audit_labels(folder, gold, groups, device):
    path = folder/'corpus.json.gz'
    require(digest(path)==json.loads((folder/'meta.json').read_text())['corpus'],'corpus digest')
    with gzip.open(path,'rt',encoding='utf8') as f:
        c = json.load(f)
    texts, rules = c['texts'], c['rules']
    require(len(texts)==len(set(texts))==len(gold)==len(rules), 'text overlap')
    require([[simulate(r,s) for s in range(8)] for r in rules]==gold.tolist(),'simulator')
    used = set()
    train = set()
    for tag,rows in c['groups'].items():
        require(groups[tag].tolist()==rows, 'changed pair index')
        for a,b,y in rows:
            require(infer(rules[a],rules[b])==y,'classification mismatch')
            (train if tag.startswith('train/') else used).update((a,b))
    require(used.isdisjoint(train),'train overlap')
    rng = Random(87013)
    roles = []
    for text, (i,p,j,v) in zip(texts,rules):
        ref = ['甲乙丙'[i] if i>=0 else None, ('已关闭','已开启')[p] if i>=0 else None,
               ('打开','关闭','切换')[v], '甲乙丙'[j] if j>=0 else None]
        row = [ref.index(w) for w,_,_ in extract(text)]
        require(set(row)=={k for k,w in enumerate(ref) if w},'missing token')
        rng.shuffle(row)
        roles.append(row+[-1]*(WIDTH-len(row)))
    return torch.tensor(roles,device=device), c['groups']


def links(net,encoded,rows,roles):
    a,b,y = rows.unbind(1)
    left = tuple(t[a] for t in encoded)
    right = tuple(t[b] for t in encoded)
    logits,ab,ba = net.pair(left,right)
    source = torch.cat([roles[a],roles[b]])
    target = torch.cat([roles[b],roles[a]])
    exists = (source[:,:,None]==target[:,None,:]).any(2)
    best = torch.cat([ab,ba])[:,:-1].argmax(2)
    match = torch.nn.functional.pad(target,(0,1),value=-2).gather(1,best)
    valid = source>=0
    right_link = source==match
    metrics = dict(present=rate(right_link[exists&valid]),
                   swap_names=rate(right_link[((source==0)|(source==3)) & (y.repeat(2)[:,None]==1)]))
    if (valid & ~exists).any():
        metrics['null'] = rate((match==-2)[valid & ~exists])
    # Suppress the cross-token comparison features at inference. This is a
    # sensitivity diagnostic, not a separately retrained baseline.
    u,v = left[2],right[2]
    no_link = net.compare(torch.cat([(u-v).abs(),u*v,torch.zeros_like(u),torch.zeros_like(u)],1))
    metrics['without_comparison'] = rate(no_link.argmax(1)==y)
    metrics['decisions_changed'] = rate(no_link.argmax(1)!=logits.argmax(1))
    return metrics


@torch.no_grad()
def main():
    p = argparse.ArgumentParser()
    p.add_argument('--data',type=Path,required=True)
    p.add_argument('--fit',type=Path,required=True)
    args = p.parse_args()
    torch.set_float32_matmul_precision('high')
    report = json.loads((args.fit/'report.json').read_text())
    require(report['meta']==digest(args.data/'meta.json'),'meta')
    require(report['code']==digest(Path(__file__).with_name('r7d_train.py')),'trainer')
    device = 'cuda'
    d,groups,train,gold,stats = load(args.data,device)
    roles,lookup = audit_labels(args.data,gold,groups,device)
    require(torch.equal(roles>=0,d['mask']),'padding')
    require([(r['mode'],r['seed']) for r in report['runs']]==[(m,s) for m in MODES for s in SEEDS],'grid')
    all_rows = []
    truth = gold.tolist()
    for mode in MODES:
        x,mask = inputs(d,mode)
        for row in [r for r in report['runs'] if r['mode']==mode]:
            path = args.fit/f"{mode}-{row['seed']}.pt"
            require(digest(path)==row['sha'],'weights')
            ck = torch.load(path,map_location=device,weights_only=True)
            for k,vs in stats.items():
                require(all(torch.equal(a,b) for a,b in zip(ck['stats'][k],vs)),'scaler')
            net = Align(mode).to(device).eval()
            net.load_state_dict(ck['net'])
            scores,encoded,maps,reject = evaluate(net,x,mask,groups,gold)
            require(scores==row['scores'],'score drift')
            trace = {tag:links(net,encoded,v,roles) for tag,v in groups.items() if not tag.startswith('train/')}
            maps, reject = maps.tolist(),reject.tolist()
            for splits in [('entity','wording','cross'),('fresh','reverse','fused'),('repeat','cross','fresh')]:
                names = list(zip(('entity','wording','cross'),splits))
                remap = {k+'/'+q:lookup[v+'/'+q] for k,v in names for q in ('A','C')}
                values = {k+'/effects':scores[v+'/effects'] for k,v in names}
                direct_chains(maps,reject,truth,remap,values)
            all_rows.append(dict(mode=mode,seed=row['seed'],links=trace))
        print('verified', mode, flush=True)
    # Post-hoc locality changes only the test adjacency. Reproduce it independently
    # of stored scores and inspect its correspondences under the same evaluator.
    from r7d_locality import nearest
    with gzip.open(args.data/'corpus.json.gz','rt',encoding='utf8') as stream:
        texts = json.load(stream)['texts']
    rng = Random(87013)
    graph = torch.tensor([nearest(text,rng) for text in texts],device=device)
    require(torch.equal(graph[train[:,:2]],d['adj'][train[:,:2]]),'train adjacency changed')
    d['adj'] = graph
    x,mask = inputs(d,'bidirectional')
    diag = json.loads((args.fit/'locality.json').read_text())
    require(diag['source']==digest(Path(__file__).with_name('r7d_locality.py')),'diagnostic changed')
    for r in diag['runs']:
        path = args.fit / f"bidirectional-{r['seed']}.pt"
        require(r['sha']==digest(path),'locality checkpoint')
        net = Align('bidirectional').to(device).eval()
        net.load_state_dict(torch.load(path,map_location=device,weights_only=True)['net'])
        scores,encoded,_,_ = evaluate(net,x,mask,groups,gold)
        require(scores==r['scores'],'locality drift')
        trace = {tag:links(net,encoded,v,roles) for tag,v in groups.items() if not tag.startswith('train/')}
        all_rows.append(dict(mode='locality',seed=r['seed'],links=trace))
    avg = {}
    for mode in (*MODES,'locality'):
        values = [r['links'] for r in all_rows if r['mode']==mode]
        avg[mode] = {k:{j:mean(s[k][j] for s in values) for j in v} for k,v in values[0].items()}
    out = dict(report=digest(args.fit/'report.json'),source=digest(Path(__file__)),models=len(report['runs']),locality=digest(args.fit/'locality.json'),
               texts=len(gold),pairs=sum(map(len,lookup.values())),transitions=gold.numel(),means=avg,runs=all_rows)
    (args.fit/'audit.json').write_text(json.dumps(out,allow_nan=False))
    print('R7D verified',len(all_rows))


if __name__ == '__main__':
    main()

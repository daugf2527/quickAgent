"""Only old pending tasks contribute to the next shared lesson purchase."""
import gzip
import json
from argparse import ArgumentParser
from collections import Counter
from pathlib import Path
from random import Random
import torch
from r8_train import digest
from r10_cases import ranker
from r11_teacher import library
from r11_cases import (TEST, SUPPORT, SPLITS, prepare, ranks, transform, retry,
                       evidence, make_batch, labels)
from r11_train import model


def load(path,meta):
    results = []
    for rec in meta['runs']:
        f = path/f"gain-{rec['seed']}.pt"
        if digest(f)!=rec['sha']:
            raise ValueError('model mismatch')
        state = torch.load(f,map_location='cpu',weights_only=True)
        net = model(len(state['mu']))
        net.load_state_dict(state['net'])
        results.append((net.eval(),state['mu'],state['std']))
    return results


@torch.no_grad()
def choose(pending,heads,seed):
    # No access to the query set or its outcomes. Shared tie break is random.
    rng = Random(seed)
    perm = rng.sample(range(4),4)
    def best(v):
        return max(perm,key=lambda j:v[j])
    result = {'random':perm[0]}
    x = torch.tensor(pending or [[[0.]*13 for _ in range(4)]],dtype=torch.float32)
    result['frequency'] = best(x[:,:,0].sum(0).tolist())
    result['overlap'] = best(x[:,:,4].sum(0).tolist())
    predictions = []
    for i,(net,mu,std) in enumerate(heads):
        scores = net(((x-mu)/std).clamp(-8,8)).squeeze(-1).sum(0)
        predictions.append(scores)
        result[f'seed{i}'] = best(scores.tolist())
    result['learned'] = best(torch.stack(predictions).mean(0).tolist())
    return result


def replay_batch(net,heads,rules,split,idx):
    group = make_batch(net,split,idx)
    pending,frontier = [],[]
    for q in group[:SUPPORT]:
        first,order,raw = prepare(net,q)
        solved = bool(labels(q).intersection(first))
        if not solved:
            pending.append(evidence(q,order))
        frontier.append((first,order,raw,solved))
    choice = choose(pending,heads,SPLITS[split][0]+idx)
    # Counterfactuals are constructed AFTER commitment. Each arm sees only
    # two new candidates; an offline upper bound can compare all four lessons.
    rows = []
    for j,q in enumerate(group):
        if j<SUPPORT:
            first,order,raw,solved = frontier[j]
        else:
            first,order,raw = prepare(net,q)
        truth = labels(q)
        if len(truth)!=1:
            raise ValueError('ambiguous statement')
        tries = {'raw':raw[:4], 'same':first+retry(order,first)}
        outcomes,_ = ranks(net,[transform(q,r) for r in rules])
        for k,indices in enumerate(outcomes):
            tries[str(k)] = first+retry(indices,first)
        rows.append(dict(answer=next(iter(truth)),first=first,tries=tries))
    return dict(split=split,idx=idx,choice=choice,rows=rows)


def summarize(groups,part):
    counts = Counter()
    methods = ('raw','same',*groups[0]['choice'])
    wins = {k:Counter() for k in methods}
    for g in groups:
        counts['batches'] += 1
        cases = g['rows'][:SUPPORT] if part=='old' else g['rows'][SUPPORT:]
        best = max(sum(r['answer'] in r['tries'][str(k)] for r in cases) for k in range(4))
        counts['oracle'] += best
        for r in cases:
            target = r['answer']
            pending = target not in r['first']
            counts['total'] += 1
            counts['pending'] += pending
            base = target in r['tries']['same']
            for name in methods:
                order = r['tries'][str(g['choice'].get(name,name))]
                ok = target in order
                wins[name].update(success=int(ok),cost=order.index(target)+1 if ok else len(order),
                                  extra=int(ok and not base),lost=int(not ok and base),
                                  restored=int(pending and ok))
    return dict(counts=counts,wins=wins)


def main():
    p = ArgumentParser()
    for k in ('prior','fit','out','teacher'):
        p.add_argument('--'+k,type=Path,required=True)
    a = p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    torch.set_num_threads(1)
    meta = json.loads((a.fit/'fit.json').read_text())
    if digest(a.teacher)!=meta['teacher'] or digest(a.prior/'global-8101.pt')!=meta['prior']:
        raise ValueError('wrong rule bank or ranker')
    rules = library(a.teacher)
    heads = load(a.fit,meta)
    net = ranker(a.prior)
    scores = {}
    ledger = a.out/'ledger.jsonl.gz'
    with gzip.open(ledger,'wt',encoding='utf8') as log:
        for split in ('held','deep','shift'):
            groups = [replay_batch(net,heads,rules,split,i) for i in range(TEST)]
            for g in groups:
                log.write(json.dumps(g,separators=(',',':'))+'\n')
            for part in ('old','new'):
                scores[split+'/'+part] = summarize(groups,part)
            print(split,scores[split+'/new']['wins']['learned'],flush=True)
    report = dict(scores=scores,fit=digest(a.fit/'fit.json'),source=digest(Path(__file__)),ledger=digest(ledger))
    (a.out/'report.json').write_text(json.dumps(report,indent=2))
    print('R11 replayed')


if __name__=='__main__':
    main()

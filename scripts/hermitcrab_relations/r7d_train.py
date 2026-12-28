"""R7-D: unsupervised token correspondence with supervised effects and pair labels."""
import argparse
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch
from torch import nn
from torch.nn import functional as F

from backbone import digest
from r7_train import BATCH, EPOCHS, SEEDS, LABELS, rate

MODES = ('bidirectional', 'independent', 'no_clause', 'no_delta')


def load(folder, device):
    info = json.loads((folder/'meta.json').read_text())
    if digest(folder/'input.pt') != info['features']:
        raise ValueError('cache changed')
    for name, sha in info['source'].items():
        if digest(Path(__file__).with_name(name)) != sha:
            raise ValueError('source changed: '+name)
    d = torch.load(folder/'input.pt', map_location=device, weights_only=True)
    groups, gold = d.pop('pairs'), d.pop('gold')
    train = torch.cat([groups['train/A'],groups['train/C']])
    ids = train[:,:2].flatten().unique()
    stats = {}
    for name in ('delta','pieces'):
        x = d[name]
        std, mu = torch.std_mean(x[ids][d['mask'][ids]],dim=0)
        stats[name] = (mu, std.clamp_min(.0001))
        d[name] = ((x-mu)/stats[name][1]).clamp(-8,8)*d['mask'].unsqueeze(-1)
    # Whole representation is used to form the differences, never as a bypass.
    d.pop('x')
    return d, groups, train, gold, stats


def inputs(d, mode):
    adj = d['adj'].float()
    neighbor = (adj/adj.sum(2,keepdim=True).clamp_min(1)) @ d['pieces']
    delta = d['delta']
    if mode == 'no_clause':
        neighbor = torch.zeros_like(neighbor)
    if mode == 'no_delta':
        delta = torch.zeros_like(delta)
    return torch.cat([d['pieces'],neighbor,delta],dim=2), d['mask']


class Align(nn.Module):
    def __init__(self, mode):
        super().__init__()
        self.mode = mode
        self.token = nn.Sequential(nn.Linear(960,64),nn.LayerNorm(64),nn.GELU(),nn.Linear(64,64))
        self.slots = nn.Linear(64,4)
        self.empty = nn.Parameter(torch.zeros(1,1,64))
        self.effect = nn.Sequential(nn.Linear(256,128),nn.GELU(),nn.Linear(128,64))
        self.reject = nn.Linear(64,1)
        self.relation = nn.Linear(64,64,bias=False)
        self.compare = nn.Sequential(nn.Linear(256,128),nn.GELU(),nn.Linear(128,len(LABELS)))

    def encode(self, x, mask):
        h = torch.cat([self.token(x),self.empty.expand(len(x),-1,-1)],1)
        valid = F.pad(mask,(0,1),value=True)
        logits = self.slots(h).transpose(1,2).masked_fill(~valid[:,None,:],-1e4)
        pooled = (logits.softmax(2) @ h).flatten(1)
        return h, valid, self.effect(pooled)

    def pair(self, left, right):
        a,ma,u = left
        b,mb,v = right
        # A learned 64x64 bilinear form, symmetrized for pair exchange.
        s = (self.relation(a) @ b.transpose(1,2) + a @ self.relation(b).transpose(1,2))/16
        s = s.clamp(-20,20).masked_fill(~(ma[:,:,None] & mb[:,None,:]),-1e4)
        row, col = s.log_softmax(2), s.log_softmax(1)
        if self.mode != 'independent':
            # Reciprocal support without a one-to-one constraint. The extra
            # position is a learned null. Several rows can select the same key.
            row = (row+col).masked_fill(~(ma[:,:,None]&mb[:,None,:]),-1e4)
            col = row
        ab, ba = row.softmax(2), col.softmax(1).transpose(1,2)
        def difference(x, y, m, w):
            r = (x[:,:-1] - w[:,:-1] @ y).abs() * m[:,:-1,None]
            return r.mean(1), r.amax(1)
        da,pa = difference(a,b,ma,ab)
        db,pb = difference(b,a,mb,ba)
        pair = torch.cat([(u-v).abs(),u*v,da+db,pa+pb],1)
        return self.compare(pair), ab, ba


def fit(x, mask, train, gold, mode, seed):
    torch.manual_seed(seed)
    model = Align(mode).to(x.device)
    opt = torch.optim.AdamW(model.parameters(),lr=.002,weight_decay=.01,foreach=True)
    schedule = torch.optim.lr_scheduler.CosineAnnealingLR(opt,EPOCHS*((len(train)+BATCH-1)//BATCH),eta_min=.0001)
    curve = []
    for epoch in range(EPOCHS):
        total = torch.zeros(3,device=x.device)
        for idx in torch.randperm(len(train),device=x.device).split(BATCH):
            a,b,y = train[idx].unbind(1)
            ids = torch.cat([a,b])
            enc = model.encode(x[ids],mask[ids])
            left,right = zip(*(z.chunk(2) for z in enc))
            logits = model.pair(left,right)[0]
            target = gold[ids]
            pair = F.cross_entropy(logits,y)
            effect = F.cross_entropy(enc[2].view(-1,8,8),target,ignore_index=-1)
            reject = F.binary_cross_entropy_with_logits(model.reject(enc[2]).flatten(),(target[:,0]<0).float())
            opt.zero_grad(set_to_none=True)
            (pair+effect+.5*reject).backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(),2.)
            opt.step()
            schedule.step()
            total += torch.stack([pair,effect,reject]).detach()*len(idx)
        if not torch.isfinite(total).all():
            raise ValueError('nonfinite loss')
        curve.append((total/len(train)).tolist())
        if epoch in (0,7,15):
            print(mode,seed,epoch+1,curve[-1],flush=True)
    return model.eval(),curve


@torch.no_grad()
def evaluate(net, x, mask, groups, gold):
    encoded = [net.encode(x[i:i+BATCH],mask[i:i+BATCH]) for i in range(0,len(x),BATCH)]
    h,m,z = (torch.cat(v) for v in zip(*encoded))
    maps = z.view(-1,8,8).argmax(1)
    reject = net.reject(z).flatten()>0
    scores = {}
    for tag,rows in groups.items():
        if tag.startswith('train/'):
            continue
        a,b,y = rows.unbind(1)
        logits,_,_ = net.pair((h[a],m[a],z[a]),(h[b],m[b],z[b]))
        pred = logits.argmax(1)
        out = dict(category=rate(pred==y),equivalence=rate((pred==0)==(y==0)))
        for j,name in enumerate(LABELS):
            if (y==j).any():
                out['recall_'+name] = rate(pred[y==j]==j)
        scores[tag] = out
    for split in sorted({k.split('/')[0] for k in scores}):
        ids = torch.cat([groups[split+'/'+t][:,:2].flatten() for t in ('A','C')]).unique()
        valid = ids[gold[ids,0]>=0]
        missing = ids[gold[ids,0]<0]
        correct = (maps[valid]==gold[valid]) & ~reject[valid,None]
        out = dict(endpoint=rate(correct),whole=rate(correct.all(1)),reject=rate(reject[missing]),
                   false_reject=rate(reject[valid]))
        rng = Random(99167)
        paths = torch.tensor([rng.sample(range(len(valid)),6) for _ in range(512)],device=x.device)
        truth = guess = torch.arange(8,device=x.device).expand(len(paths),-1)
        ok = torch.ones(len(paths),device=x.device,dtype=torch.bool)
        for step,col in enumerate(paths.T,1):
            op = valid[col]
            truth = gold[op].gather(1,truth)
            guess = maps[op].gather(1,guess)
            ok &= ~reject[op]
            if step%2==0:
                out[f'chain{step}'] = rate((truth==guess) & ok[:,None])
        scores[split+'/effects'] = out
    return scores,(h,m,z),maps,reject


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--data',type=Path,required=True)
    p.add_argument('--out',type=Path,required=True)
    args = p.parse_args()
    args.out.mkdir(parents=True,exist_ok=False)
    torch.set_float32_matmul_precision('high')
    d,groups,train,gold,stats = load(args.data,'cuda')
    rows = []
    for mode in MODES:
        x,mask = inputs(d,mode)
        for seed in SEEDS:
            model,curve = fit(x,mask,train,gold,mode,seed)
            path = args.out/f'{mode}-{seed}.pt'
            torch.save(dict(net=model.state_dict(),mode=mode,seed=seed,stats=stats),path)
            scores = evaluate(model,x,mask,groups,gold)[0]
            rows.append(dict(mode=mode,seed=seed,curve=curve,scores=scores,sha=digest(path)))
            (args.out/'progress.json').write_text(json.dumps(rows,allow_nan=False))
            print('saved',path.name,flush=True)
    means = {}
    for mode in MODES:
        group = [r['scores'] for r in rows if r['mode']==mode]
        means[mode] = {k:{j:mean(s[k][j] for s in group) for j in v} for k,v in group[0].items()}
    report = dict(runs=rows,means=means,epochs=EPOCHS,batch=BATCH,pairs=len(train),code=digest(Path(__file__)),
                  meta=digest(args.data/'meta.json'),device=torch.cuda.get_device_name())
    (args.out/'report.json').write_text(json.dumps(report,allow_nan=False))
    print('R7D complete',len(rows))


if __name__ == '__main__':
    main()

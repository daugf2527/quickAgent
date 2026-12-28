"""R8 symbolic experiment: train a rewrite verifier and a search policy separately."""
import argparse
import hashlib
import json
from pathlib import Path
from random import Random

import torch
from torch import nn
from torch.nn import functional as F

from r8_expr import example, hit, make_split, pair_features, poly, valid_features

SEEDS = (8101, 8111, 8117)
MODES = ('global','local','overlap')
TRAIN = 8192
TEST = 384
EPOCHS = 18
BATCH = 256


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def actions(left,right):
    # Two candidate auxiliary expressions for each bridge. All proposals,
    # including the wrong one, are valid identities, not necessarily useful.
    for i in range(len(left)):
        for j,r in enumerate(right):
            for alt in range(1+int(r[0]=='bridge')):
                yield i,j,alt


def batch_data(puzzles, device):
    # Group by recipe count, so neither target nor padding is an input feature.
    buckets = {}
    validity, labels = [], []
    for idx,(left,right,i,j) in enumerate(puzzles):
        candidates = list(actions(left,right))
        features = [pair_features(left[a],right[b])+[alt] for a,b,alt in candidates]
        target = candidates.index((i,j,int(not hit(left[i],right[j]))))
        buckets.setdefault(len(features),[]).append((idx,features,target))
        # One sampled branch on each side plus its hard negative. No label bits
        # in the inputs: signs follow the exact ordered polynomial oracle.
        for branch in (left[idx%len(left)], right[idx%len(right)]):
            for good in (True,False):
                x,y = example(branch,good)
                label = poly(x)==poly(y)
                if label!=good:
                    raise ValueError('invalid sampling')
                validity.append(valid_features(x,y))
                labels.append(int(label))
    data = []
    for size,rows in sorted(buckets.items()):
        ids,feat,target = zip(*rows)
        data.append((ids,torch.tensor(feat,device=device,dtype=torch.float32),torch.tensor(target,device=device)))
    return data,torch.tensor(validity,device=device,dtype=torch.float32),torch.tensor(labels,device=device)


def network(width, outputs):
    return nn.Sequential(nn.Linear(width,64),nn.GELU(),nn.Linear(64,64),nn.GELU(),nn.Linear(64,outputs))


def view(x,mode):
    if mode=='global':
        return x
    out = x.clone()
    out[...,26:42] = 0
    if mode=='overlap':
        out[...,26] = x[...,26:42].sum(-1)
    elif mode!='local':
        raise ValueError(mode)
    return out


def train(batches, width, classes, seed, device):
    torch.manual_seed(seed)
    model = network(width,classes).to(device)
    opt = torch.optim.AdamW(model.parameters(),lr=.004,weight_decay=.01)
    rng = Random(seed)
    curve = []
    for _ in range(EPOCHS):
        losses = []
        order = [(x,y,idx) for x,y in batches for idx in torch.randperm(len(x),device=device).split(BATCH)]
        rng.shuffle(order)
        for x,y,idx in order:
            pred = model(x[idx])
            if classes==1:
                pred = pred.squeeze(-1)
            loss = F.cross_entropy(pred,y[idx])
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            losses.append(loss.detach()*len(idx))
        curve.append(torch.stack(losses).sum().item()/sum(len(y) for _,y in batches))
    return model.eval(),curve


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--device',default='cuda')
    p.add_argument('--out',type=Path,required=True)
    args = p.parse_args()
    args.out.mkdir(parents=True,exist_ok=False)
    print('building',TRAIN,'puzzles',flush=True)
    puzzles = make_split('train',TRAIN)
    buckets,x,y = batch_data(puzzles,args.device)
    counts = {str(v.size(1)):len(v) for _,v,_ in buckets}
    print('ready',counts,'validity pairs',len(y),flush=True)
    rows = []
    for mode in ('validity',*MODES):
        batches = [(x,y)] if mode=='validity' else [(view(v,mode),t) for _,v,t in buckets]
        width = batches[0][0].size(-1)
        for seed in SEEDS:
            net,curve = train(batches,width,2 if mode=='validity' else 1,seed,args.device)
            path = args.out/f'{mode}-{seed}.pt'
            torch.save(dict(model=net.state_dict(),mode=mode,seed=seed,width=width),path)
            rows.append(dict(mode=mode,seed=seed,sha=digest(path),loss=curve))
            print('saved',path.name,curve[-1],flush=True)
    report = dict(counts=counts,train=TRAIN,validity=len(y),epochs=EPOCHS,seeds=SEEDS,runs=rows,
                  device=torch.cuda.get_device_name() if args.device=='cuda' else 'cpu',
                  source={f:digest(Path(__file__).with_name(f)) for f in ['r8_expr.py','r8_train.py']})
    (args.out/'fit.json').write_text(json.dumps(report,allow_nan=False))
    print('fit complete',len(rows))


if __name__=='__main__':
    main()

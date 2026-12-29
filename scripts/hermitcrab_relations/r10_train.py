"""Train three-way post-pause dispatch. R8 and both R9 heads are frozen."""
from argparse import ArgumentParser
from pathlib import Path
import json

import torch
from torch import nn
from torch.nn import functional as F

from r8_train import digest
from r9_train import SEEDS
from r9_replay import pause
from r10_cases import build, teachers, observe, target, PREV_SHA, ACTIONS, QUOTA, CAP

TRAIN = 3072
TEST = 384
EPOCHS = 24
MODES = ('preview','blind')


def net(width):
    return nn.Sequential(nn.Linear(width,64),nn.GELU(),nn.Linear(64,32),nn.GELU(),nn.Linear(32,3))


def fit(x,y,seed):
    torch.manual_seed(seed)
    std,mu = torch.std_mean(x,0)
    std = std.clamp_min(.0001)
    x = ((x-mu)/std).clamp(-8,8)
    model = net(x.size(1)).to(x.device)
    opt = torch.optim.AdamW(model.parameters(),lr=.003,weight_decay=.01)
    # Mild reweighting counteracts the predominance of genuine rule gaps.
    weights = y.bincount(minlength=3).float().clamp_min(1).rsqrt()
    losses = []
    for _ in range(EPOCHS):
        total = torch.zeros((),device=x.device)
        for idx in torch.randperm(len(y),device=x.device).split(256):
            loss = F.cross_entropy(model(x[idx]),y[idx],weight=weights)
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            total += loss.detach()*len(idx)
        losses.append(total.item()/len(y))
    return dict(model=model.state_dict(),mu=mu,std=std,seed=seed),losses


def main():
    p = ArgumentParser()
    for name in ('prior','prev','out'):
        p.add_argument('--'+name,type=Path,required=True)
    args = p.parse_args()
    args.out.mkdir(parents=True,exist_ok=False)
    torch.set_num_threads(1)
    print('building',TRAIN,flush=True)
    tasks = build(args.prior,'learn10',TRAIN)
    runs = []
    for seed in SEEDS:
        stop,_ = teachers(args.prev,seed)
        items = []
        for t,alt,_ in tasks:
            tried,why = pause(t,stop)
            if why!='solved':
                items.append((t,alt,tried))
        y = torch.tensor([target(*item) for item in items],device='cuda')
        for mode in MODES:
            x = torch.tensor([observe(*item,preview=mode=='preview') for item in items],device='cuda')
            state,curve = fit(x,y,seed)
            path = args.out/f'{mode}-{seed}.pt'
            torch.save(dict(mode=mode,**state),path)
            rows = y.bincount(minlength=3).tolist()
            runs.append(dict(mode=mode,seed=seed,counts=rows,loss=curve,sha=digest(path)))
            print('saved',path.name,rows,curve[-1],flush=True)
    files = ['r10_cases.py','r10_train.py','r9_memory.py','r9_train.py','r9_replay.py','r8_expr.py','r8_train.py','r8_search.py']
    info = dict(train=TRAIN,epochs=EPOCHS,prev=PREV_SHA,prior=digest(args.prior/'global-8101.pt'),
                seeds=SEEDS,actions=ACTIONS,quota=QUOTA,cap=CAP,runs=runs,device=torch.cuda.get_device_name(),
                source={f:digest(Path(__file__).with_name(f)) for f in files})
    (args.out/'fit.json').write_text(json.dumps(info,allow_nan=False,indent=2))
    print('R10 trained',len(runs))


if __name__=='__main__':
    main()

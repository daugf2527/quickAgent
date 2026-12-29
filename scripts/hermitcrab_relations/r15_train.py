"""Learn matched curiosity value functions from the same offline interventions."""
import json
from argparse import ArgumentParser, Namespace
from concurrent.futures import ProcessPoolExecutor
from functools import partial
from pathlib import Path
import torch
from torch import nn
from r12_train import digest
from r14_replay import restore
from r15_lab import TRAIN, HORIZON, WEIGHT, MODES, examples

SEEDS=(15001,15007,15013)
ARMS=MODES+('no_state',)
EPOCHS=24


def parent(a):
    _,nets=restore(Namespace(fit=a.fit14,prior=a.prior,teacher=a.teacher))
    d=nets['memory',14009].decay().detach().tolist()
    if len(d)!=8:
        raise ValueError('decay width')
    return tuple(d)


def args(evaluate=False):
    p=ArgumentParser()
    paths=['out','teacher','prior','fit14']
    if evaluate:
        paths.append('fit')
    for name in paths:
        p.add_argument('--'+name,type=Path,required=True)
    return p.parse_args()


def target(y,arm):
    task,novelty,error,progress,discovery=y.unbind(1)
    bonus={'task':0.,'novelty':novelty,'error':error,'progress':progress,
           'discovery':discovery,'combined':(progress+discovery)/2,
           'no_state':(progress+discovery)/2}
    return task+WEIGHT*bonus[arm]


class Value(nn.Module):
    def __init__(self,arm):
        super().__init__()
        self.arm=arm
        self.head=nn.Sequential(nn.Linear(19,48),nn.GELU(),nn.Linear(48,24),nn.GELU(),nn.Linear(24,1))

    def forward(self,x):
        if self.arm=='no_state':
            x=torch.cat((x[...,:11],torch.zeros_like(x[...,11:])),dim=-1)
        return self.head(x).squeeze(-1)


def fit(x,y,arm,seed):
    torch.manual_seed(seed)
    net=Value(arm).to(x.device)
    opt=torch.optim.AdamW(net.parameters(),lr=.004)
    z=target(y,arm)
    losses=[]
    for _ in range(EPOCHS):
        total=torch.zeros((),device=x.device)
        for idx in torch.randperm(len(x),device=x.device).split(4096):
            loss=(net(x[idx])-z[idx]).square().mean()
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            total+=loss.detach()*len(idx)
        losses.append(total.item()/len(x))
    return net,losses


def main():
    a=args()
    a.out.mkdir(exist_ok=False)
    d=parent(a)
    with ProcessPoolExecutor(4) as pool:
        rows=[r for b in pool.map(partial(examples,decay=d),range(TRAIN),chunksize=8) for r in b]
    x,y=[torch.tensor(v,dtype=torch.float32,device='cuda') for v in zip(*rows)]
    print('offline rows',x.shape,y.shape)
    runs=[]
    for seed in SEEDS:
        for arm in ARMS:
            net,loss=fit(x,y,arm,seed)
            path=a.out/f'{arm}-{seed}.pt'
            torch.save(net.state_dict(),path)
            runs.append(dict(seed=seed,arm=arm,sha=digest(path),loss=loss))
            print('saved',path,loss[-1])
    names=('r15_lab.py','r15_train.py','r14_replay.py','r13_stream.py')
    meta=dict(device=torch.cuda.get_device_name(),epochs=EPOCHS,weight=WEIGHT,horizon=HORIZON,
              rows=len(rows),decay=d,fit14=digest(a.fit14/'fit.json'),runs=runs,
              source={n:digest(Path(__file__).with_name(n)) for n in names})
    (a.out/'fit.json').write_text(json.dumps(meta,indent=2,allow_nan=False))
    print('R15 trained')


if __name__=='__main__':
    main()

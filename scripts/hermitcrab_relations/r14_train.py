"""Fit R14 horizon selectors with the same data, seeds, width and training budget."""
import json
from argparse import ArgumentParser
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
import torch
from torch import nn
from r12_train import digest
from r13_replay import load
from r14_affect import TRAIN,BLOCK,ROUNDS,HORIZON,SENSORS,examples

SEEDS=(14009,14011,14029)
MODES=('memory','instant','masked','fixed')
EPOCHS=48


class Gate(nn.Module):
    def __init__(self,mode):
        super().__init__()
        self.mode=mode
        self.raw=nn.Parameter(torch.full((8,),1.38629436),requires_grad=mode=='memory')
        self.head=nn.Sequential(nn.Linear(25,48),nn.GELU(),nn.Linear(48,24),nn.GELU(),nn.Linear(24,3))

    def decay(self):
        return self.raw.sigmoid() if self.mode=='memory' else torch.full_like(self.raw,.8)

    def scores(self,context,last,state):
        if self.mode=='masked':
            last=torch.zeros_like(last)
        if self.mode in ('masked','instant'):
            state=torch.zeros_like(state)
        return self.head(torch.cat((context,last,state),dim=-1))

    def forward(self,x,h):
        # Batched convolution equivalent to state <- d*state+(1-d)*feedback.
        # Strict past only: round zero has no signals; round t stops at t-1.
        t=torch.arange(0,ROUNDS,BLOCK,device=x.device)
        lag=t[:,None]-1-torch.arange(ROUNDS,device=x.device)
        d=self.decay().view(8,1,1)
        weights=(1-d)*d.pow(lag.clamp_min(0))*(lag>=0)
        state=(weights @ h.permute(2,1,0)).permute(2,1,0)
        last=torch.cat([torch.zeros_like(h[:,:1]),h[:,1:-1:BLOCK]],dim=1)
        return self.scores(x,last,state)


def fit(mode,seed,x,h,y):
    torch.manual_seed(seed)
    net=Gate(mode).to(x.device)
    groups=[dict(params=net.head.parameters(),lr=.003)]
    if mode=='memory':
        groups.append(dict(params=[net.raw],lr=.025,weight_decay=0.))
    optimizer=torch.optim.AdamW(groups)
    losses=[]
    for _ in range(EPOCHS):
        total=torch.zeros((),device=x.device)
        for idx in torch.randperm(len(x),device=x.device).split(64):
            loss=(net(x[idx],h[idx])-y[idx]).square().mean()
            optimizer.zero_grad(set_to_none=True)
            loss.backward()
            optimizer.step()
            total+=loss.detach()*len(idx)
        losses.append(total.item()/len(x))
    return net,losses


def main():
    p=ArgumentParser()
    for key in ('teacher','out','prior'):
        p.add_argument('--'+key,type=Path,required=True)
    a=p.parse_args()
    a.out.mkdir(exist_ok=False)
    load(a.prior,a.teacher)
    with ProcessPoolExecutor(max_workers=4) as pool:
        rows=list(pool.map(examples,range(TRAIN),chunksize=8))
    x,h,y=[torch.tensor(data,dtype=torch.float32,device='cuda') for data in zip(*rows)]
    print('training',x.shape,h.shape,y.shape)
    runs=[]
    for mode in MODES:
        for seed in SEEDS:
            net,mse=fit(mode,seed,x,h,y)
            path=a.out/f'{mode}-{seed}.pt'
            torch.save(net.state_dict(),path)
            d=net.decay().detach().tolist() if mode in ('memory','fixed') else None
            runs.append(dict(mode=mode,seed=seed,sha=digest(path),mse=mse,decay=d))
            print('saved',path,mse[-1])
    names=('r14_affect.py','r14_train.py','r13_replay.py','r13_guard.py','r13_stream.py')
    meta=dict(device=torch.cuda.get_device_name(),runs=runs,steps=TRAIN*ROUNDS//BLOCK,
              streams=TRAIN,horizon=HORIZON,epochs=EPOCHS,sensors=SENSORS,
              prior=digest(a.prior/'fit.json'),teacher=digest(a.teacher),
              source={name:digest(Path(__file__).with_name(name)) for name in names})
    (a.out/'fit.json').write_text(json.dumps(meta,indent=2,allow_nan=False))
    print('R14 trained')


if __name__=='__main__':
    main()

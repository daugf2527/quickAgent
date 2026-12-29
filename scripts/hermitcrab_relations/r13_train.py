"""Train a proposal selector on paired six-round interventions; R12 weights untouched."""
import json
from argparse import ArgumentParser
from pathlib import Path
import torch
from torch import nn
from r11_teacher import library
from r12_train import TEACHER,digest
from r13_stream import TRAIN, HORIZON, stream, examples

SEEDS=(13001,13007,13009)
MODES=('adaptive','static')


class Value(nn.Module):
    def __init__(self,mode):
        super().__init__()
        self.static=mode=='static'
        self.net=nn.Sequential(nn.Linear(17,48),nn.GELU(),nn.Linear(48,24),nn.GELU(),nn.Linear(24,1))

    def forward(self,x):
        if self.static:
            x=torch.cat([torch.zeros_like(x[:,:9]),x[:,9:]],1)
        return self.net(x).flatten()


def train(x,y,mode,seed):
    torch.manual_seed(seed)
    network=Value(mode).to(x.device)
    optimizer=torch.optim.AdamW(network.parameters(),lr=.003)
    losses=[]
    for _ in range(32):
        total=torch.zeros((),device=x.device)
        for idx in torch.randperm(len(x),device=x.device).split(1024):
            loss=(network(x[idx])-y[idx]).square().mean()
            optimizer.zero_grad(set_to_none=True)
            loss.backward()
            optimizer.step()
            total+=loss.detach()*len(idx)
        losses.append(total.item()/len(x))
    return network.state_dict(),losses


def main():
    p=ArgumentParser()
    p.add_argument('--teacher',type=Path,required=True)
    p.add_argument('--out',type=Path,required=True)
    a=p.parse_args()
    if digest(a.teacher)!=TEACHER or len(library(a.teacher))!=4:
        raise ValueError('teacher cache drift')
    a.out.mkdir(exist_ok=False)
    rows=[]
    for i in range(TRAIN):
        rows.extend(examples(stream('train',i),19031+i))
        if (i+1)%128==0:
            print('streams',i+1,'examples',len(rows))
    x,y=[torch.tensor(v,device='cuda',dtype=torch.float32) for v in zip(*rows)]
    runs=[]
    for mode in MODES:
        for seed in SEEDS:
            weights,mse=train(x,y,mode,seed)
            path=a.out/f'{mode}-{seed}.pt'
            torch.save(weights,path)
            runs.append(dict(mode=mode,seed=seed,mse=mse,sha=digest(path)))
            print('saved',path,mse[-1])
    files=['r13_train.py','r13_stream.py','r12_graph.py','r12_train.py','r11_teacher.py','r8_expr.py']
    meta=dict(device=torch.cuda.get_device_name(),runs=runs,streams=TRAIN,labels=len(rows),teacher=TEACHER,
              horizon=HORIZON,source={f:digest(Path(__file__).with_name(f)) for f in files})
    (a.out/'fit.json').write_text(json.dumps(meta,indent=2,allow_nan=False))
    print('R13 trained')


if __name__=='__main__':
    main()

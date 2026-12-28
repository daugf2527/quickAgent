"""Train on exact support-set lookahead, blind to future demand."""
from argparse import ArgumentParser
from hashlib import sha256
from pathlib import Path
import json

import torch
from torch import nn
from r11_teacher import library
from r12_graph import TRAIN,generate,supervised

SEEDS = (12007,12011,12037)
MODES = ('graph','blind')
EPOCHS = 18
TEACHER = '40a9ea9bb99fc653d0e4957692bf1b605276630b1656abfceb0d6ecc1822ea5a'


def digest(p):
    return sha256(p.read_bytes()).hexdigest()


class Value(nn.Module):
    def __init__(self,mode):
        super().__init__()
        self.blind = mode=='blind'
        self.edge = nn.Sequential(nn.Linear(5,24),nn.GELU(),nn.Linear(24,16))
        self.head = nn.Sequential(nn.Linear(20,48),nn.GELU(),nn.Linear(48,24),nn.GELU(),nn.Linear(24,1))
        self.register_buffer('dist',torch.tensor([.5,1/3,.25,.2,0.]).reshape(1,5,1))

    def forward(self,x):
        downstream = x[:,4:].reshape(-1,5,4)
        if self.blind:
            downstream = torch.zeros_like(downstream)
        costs = self.dist.expand(len(x),-1,-1)
        emb = self.edge(torch.cat([downstream,costs],dim=2))
        summary = (emb*downstream[:,:,3:4]).sum(1)
        return self.head(torch.cat([x[:,:4],summary],dim=1)).flatten()


def train(x,y,mode,seed):
    torch.manual_seed(seed)
    model = Value(mode).to(x.device)
    optimizer = torch.optim.AdamW(model.parameters(),lr=.003)
    losses = []
    for _ in range(EPOCHS):
        total = torch.zeros((),device=x.device)
        for idx in torch.randperm(len(y),device=x.device).split(2048):
            loss = (model(x[idx])-y[idx]).square().mean()
            optimizer.zero_grad(set_to_none=True)
            loss.backward()
            optimizer.step()
            total += loss.detach()*len(idx)
        losses.append(total.item()/len(y))
    return model.state_dict(),losses


def main():
    p = ArgumentParser()
    p.add_argument('--teacher',type=Path,required=True)
    p.add_argument('--out',type=Path,required=True)
    a = p.parse_args()
    if digest(a.teacher)!=TEACHER or len(library(a.teacher))!=4:
        raise ValueError('teacher cache changed')
    a.out.mkdir(parents=True,exist_ok=False)
    rows = [r for i in range(TRAIN) for r in supervised(generate('train',i))]
    x,y = [torch.tensor(a,device='cuda',dtype=torch.float32) for a in zip(*rows)]
    print('labels',len(y),flush=True)
    runs = []
    for mode in MODES:
        for seed in SEEDS:
            weights,loss = train(x,y,mode,seed)
            path = a.out/f'{mode}-{seed}.pt'
            torch.save(weights,path)
            runs.append(dict(mode=mode,seed=seed,loss=loss,sha=digest(path)))
            print('saved',path,loss[-1],flush=True)
    names = ('r12_graph.py','r12_train.py','r11_teacher.py','r8_expr.py')
    meta = dict(device=torch.cuda.get_device_name(),runs=runs,teacher=TEACHER,epochs=EPOCHS,
                batches=TRAIN,labels=len(y),source={s:digest(Path(__file__).with_name(s)) for s in names})
    (a.out/'fit.json').write_text(json.dumps(meta,indent=2,allow_nan=False))
    print('R12 trained')


if __name__=='__main__':
    main()

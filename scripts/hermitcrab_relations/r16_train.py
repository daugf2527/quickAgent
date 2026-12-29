"""R16 matched training: every arm sees the same behavior data and minibatch order."""
import json
from argparse import ArgumentParser
from concurrent.futures import ProcessPoolExecutor
from functools import partial
from pathlib import Path

import torch
from torch import nn
from r12_train import digest
from r15_train import SEEDS
from r16_interest import CHANNELS, DECAY, TRAIN, samples

MODES = ('masked','global','flat','bound')
EPOCHS = 24


def args(test=False):
    p = ArgumentParser()
    for k in ('prior','out') + (('fit',) if test else ()):
        p.add_argument('--'+k,type=Path,required=True)
    return p.parse_args()


def select(x,mode):
    base = x[...,:19]
    offset = {'masked':19,'global':19,'bound':25,'flat':31}[mode]
    trace = x[...,offset:offset+6]
    return torch.cat((base,torch.zeros_like(trace) if mode=='masked' else trace),dim=-1)


def net():
    return nn.Sequential(nn.Linear(25,48),nn.GELU(),nn.Linear(48,24),nn.GELU(),nn.Linear(24,1))


def fit(x,y,seed):
    torch.manual_seed(seed)
    model = net().to(x.device)
    opt = torch.optim.AdamW(model.parameters(),lr=.004)
    losses = []
    for _ in range(EPOCHS):
        total = torch.zeros((),device=x.device)
        for idx in torch.randperm(len(x),device=x.device).split(4096):
            loss = (model(x[idx]).flatten()-y[idx]).square().mean()
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            total += loss.detach()*len(idx)
        losses.append(total.item()/len(x))
    return model.cpu().state_dict(),losses


def main():
    a = args()
    a.out.mkdir(exist_ok=False)
    parent = json.loads((a.prior/'fit.json').read_text())
    for f,h in parent['source'].items():
        if digest(Path(__file__).with_name(f))!=h:
            raise ValueError(f)
    decay = parent['decay']
    with ProcessPoolExecutor(4) as pool:
        rows = [r for batch in pool.map(partial(samples,decay=decay),range(TRAIN),chunksize=8) for r in batch]
    x,y = [torch.tensor(v,dtype=torch.float32,device='cuda') for v in zip(*rows)]
    print('examples',x.shape,y.shape)
    runs = []
    for mode in MODES:
        xx = select(x,mode)
        for seed in SEEDS:
            state,loss = fit(xx,y,seed)
            path = a.out/f'{mode}-{seed}.pt'
            torch.save(state,path)
            runs.append(dict(mode=mode,seed=seed,loss=loss,sha=digest(path)))
            print(path,loss[-1])
    files = ('r16_train.py','r16_interest.py','r15_lab.py','r13_stream.py','r12_graph.py')
    meta = dict(source={f:digest(Path(__file__).with_name(f)) for f in files},
                prior=digest(a.prior/'fit.json'),context=decay,channels=CHANNELS,decay=DECAY,
                device=torch.cuda.get_device_name(),rows=len(x),runs=runs,epochs=EPOCHS,worlds=TRAIN)
    (a.out/'fit.json').write_text(json.dumps(meta,indent=2,allow_nan=False))
    print('R16 trained')


if __name__=='__main__':
    main()

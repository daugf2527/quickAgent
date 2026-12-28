"""Score candidate lessons by expected net rescues on a pending task."""
import json
from argparse import ArgumentParser
from pathlib import Path
import torch
from torch import nn
from r8_train import digest
from r10_cases import ranker
from r11_teacher import library
from r11_cases import training, TRAIN, SUPPORT, TRANSFER

SEEDS = (11003,11027,11047)
EPOCHS = 24


def model(n):
    return nn.Sequential(nn.Linear(n,32),nn.GELU(),nn.Linear(32,16),nn.GELU(),nn.Linear(16,1))


def fit(x,y,seed):
    torch.manual_seed(seed)
    std,mu = torch.std_mean(x,dim=(0,1))
    std = std.clamp_min(.0001)
    x = ((x-mu)/std).clamp(-8,8)
    net = model(x.size(-1)).to(x.device)
    opt = torch.optim.AdamW(net.parameters(),lr=.003)
    losses = []
    for _ in range(EPOCHS):
        total = torch.zeros((),device=x.device)
        for ids in torch.randperm(len(y),device=x.device).split(128):
            loss = (net(x[ids]).squeeze(-1)-y[ids]).square().mean()
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            total += loss.detach()*len(ids)
        losses.append(total.item()/len(y))
    return dict(mu=mu,std=std,net=net.state_dict()),losses


def main():
    p = ArgumentParser()
    for key in ('prior','teacher','out'):
        p.add_argument('--'+key,type=Path,required=True)
    a = p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    torch.set_num_threads(1)
    rules = library(a.teacher)
    from r9_memory import PIN
    if digest(a.prior/'global-8101.pt')!=PIN:
        raise ValueError('wrong R8 weight')
    rows = list(training(ranker(a.prior),rules))
    x,y = [torch.tensor(z,device='cuda',dtype=torch.float32) for z in zip(*rows)]
    print('pending',len(y),flush=True)
    runs = []
    for seed in SEEDS:
        state,loss = fit(x,y,seed)
        path = a.out/f'gain-{seed}.pt'
        torch.save(state,path)
        runs.append(dict(seed=seed,loss=loss,sha=digest(path)))
        print('saved',path,loss[-1],flush=True)
    names = ('r11_train.py','r11_cases.py','r11_teacher.py','r8_expr.py','r8_search.py',
             'r8_train.py','r10_cases.py','r9_memory.py','r9_train.py','r9_replay.py')
    meta = dict(train=TRAIN*(SUPPORT+TRANSFER),pending=len(y),runs=runs,epochs=EPOCHS,
                gains={str(i):int((y==i).sum()) for i in (-1,0,1)},teacher=digest(a.teacher),
                source={k:digest(Path(__file__).with_name(k)) for k in names},prior=PIN,
                device=torch.cuda.get_device_name())
    (a.out/'fit.json').write_text(json.dumps(meta,indent=2,allow_nan=False))
    print('R11 trained')


if __name__=='__main__':
    main()

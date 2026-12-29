"""Train two heads from controlled interventions on the R8 rewrite library."""
from argparse import ArgumentParser
from pathlib import Path
import json

import torch
from torch import nn
from torch.nn import functional as F

from r8_train import digest
from r9_memory import generate, stop_x, wake_x, LIMIT, RETRY, PIN

TRAIN = 4096
TEST = 512
SEEDS = (9101,9111,9127)
EPOCHS = 16
THRESHOLD = .5


def dataset(tasks):
    stop, wake = [], []
    for t in tasks:
        tried = ()
        for k in range(LIMIT+1):
            available = t.available(tried)
            # Learner never receives target, rule type, episode ID or intervention class.
            blocked = t.answer not in available
            if available and k<LIMIT:
                stop.append((stop_x(t,tried),int(blocked)))
            for event in t.events:
                can = t.available(tried,event)
                useful = blocked and t.answer in can[:RETRY]
                wake.append((wake_x(t,tried,event),int(useful)))
            if not available or available[0]==t.answer:
                break
            tried += (available[0],)
    return {'stop':stop,'wake':wake}


def net(width):
    return nn.Sequential(nn.Linear(width,48),nn.GELU(),nn.Linear(48,24),nn.GELU(),nn.Linear(24,1))


def fit(data,device,seed):
    torch.manual_seed(seed)
    xs,ys = zip(*data)
    x,y = torch.tensor(xs,dtype=torch.float32,device=device),torch.tensor(ys,dtype=torch.float32,device=device)
    std,mu = torch.std_mean(x,0)
    std = std.clamp_min(.0001)
    x = ((x-mu)/std).clamp(-8,8)
    model = net(x.shape[1]).to(device)
    opt = torch.optim.AdamW(model.parameters(),lr=.003,weight_decay=.01)
    losses = []
    for _ in range(EPOCHS):
        total = torch.zeros((),device=device)
        for ids in torch.randperm(len(y),device=device).split(1024):
            logits = model(x[ids]).flatten()
            loss = F.binary_cross_entropy_with_logits(logits,y[ids])
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            total += loss.detach()*len(ids)
        losses.append(total.item()/len(y))
    return dict(weights=model.state_dict(),mu=mu,std=std,seed=seed),losses


def main():
    p = ArgumentParser()
    p.add_argument('--prior',type=Path,required=True)
    p.add_argument('--out',type=Path,required=True)
    p.add_argument('--device',default='cuda')
    args = p.parse_args()
    args.out.mkdir(parents=True,exist_ok=False)
    torch.set_num_threads(2)
    print('generating R9',TRAIN,flush=True)
    tasks = generate(args.prior,'train',TRAIN)
    data = dataset(tasks)
    sizes = {k:[len(v),sum(y for _,y in v)] for k,v in data.items()}
    print('samples and positives',sizes,flush=True)
    runs = []
    for head,rows in data.items():
        for seed in SEEDS:
            state,loss = fit(rows,args.device,seed)
            path = args.out/f'{head}-{seed}.pt'
            torch.save(state,path)
            runs.append(dict(head=head,seed=seed,loss=loss,sha=digest(path)))
            print('saved',path.name,loss[-1],flush=True)
    source = {n:digest(Path(__file__).with_name(n)) for n in ('r8_expr.py','r8_train.py','r8_search.py','r9_memory.py','r9_train.py')}
    info = dict(train=TRAIN,epochs=EPOCHS,threshold=THRESHOLD,sizes=sizes,runs=runs,source=source,prior=PIN,
                device=torch.cuda.get_device_name() if args.device=='cuda' else 'cpu')
    (args.out/'fit.json').write_text(json.dumps(info,allow_nan=False))
    print('R9 trained',len(runs))


if __name__=='__main__':
    main()

"""Learn the value of a proposed experiment using source episodes only."""
import argparse
import json
from pathlib import Path

import torch
from torch import nn

from backbone import digest
from hrem import OBS, HISTORY
from hrem_tasks import lessons, split


def net():
    return nn.Sequential(nn.Linear(len(OBS) + len(HISTORY), 32), nn.ReLU(),
                         nn.Linear(32, 16), nn.ReLU(), nn.Linear(16, 1))


def fit(x, y, history, device):
    torch.manual_seed(9482)
    model = net().to(device)
    optim = torch.optim.AdamW(model.parameters(), lr=.004)
    if not history:
        x = x.clone()
        x[:, len(OBS):] = 0
    losses = []
    for epoch in range(40):
        for ids in torch.randperm(len(x), device=device).split(4096):
            loss = (model(x[ids]).flatten() - y[ids]).square().mean()
            optim.zero_grad(set_to_none=True)
            loss.backward()
            optim.step()
        if epoch in (0, 9, 19, 39):
            with torch.no_grad():
                losses.append((model(x).flatten() - y).square().mean().item())
    return dict(mse=losses, weights={k: v.tolist() for k, v in model.state_dict().items()})


def load_scorer(policy, mode):
    if mode not in ('transfer', 'no_history'):
        return None
    if policy['features'] != list(OBS + HISTORY):
        raise ValueError('unexpected policy features')
    model = net().eval()
    model.load_state_dict({k: torch.tensor(v) for k, v in policy[mode]['weights'].items()})

    @torch.no_grad()
    def score(rows):
        return model(torch.tensor(rows, dtype=torch.float32)).flatten().tolist()
    return score


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--device', default='cpu')
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    torch.set_num_threads(1)
    source, _ = split()
    rows, gains = zip(*lessons(source))
    x = torch.tensor(rows, dtype=torch.float32, device=args.device)
    y = torch.tensor(gains, device=args.device)
    print('source tasks', len(source), 'candidates', len(x), flush=True)
    policy = dict(version=1, features=list(OBS + HISTORY), tasks=source, candidates=len(x),
                  device=torch.cuda.get_device_name() if x.is_cuda else 'cpu', torch=torch.__version__,
                  code={f.name: digest(f) for f in Path(__file__).parent.glob('*.py')})
    for mode in ('transfer', 'no_history'):
        policy[mode] = fit(x, y, mode == 'transfer', args.device)
        print(mode, policy[mode]['mse'], flush=True)
    (args.out / 'policy.json').write_text(json.dumps(policy, allow_nan=False), encoding='utf8')


if __name__ == '__main__':
    main()

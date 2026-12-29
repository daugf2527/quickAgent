"""HREM2: fit paired method-value networks; never train on evaluation rollouts."""
from argparse import ArgumentParser
import json
from pathlib import Path

import torch
from torch import nn

from backbone import digest
from method_memory import METHODS, partition, training_examples

SPLITS = (57013, 57037, 57059)
INITIALIZATIONS = (6827, 6857, 6883)


class MethodNet(nn.Module):
    """Two 64-channel streams; their interaction yields an 8x8 method code."""
    def __init__(self):
        super().__init__()
        self.current = nn.Linear(64, 64)
        self.recall = nn.Linear(64, 64)
        self.couple = nn.Linear(64, 64, bias=False)
        self.reduce = nn.Linear(64, 64)
        self.value = nn.Linear(8, 1)

    def forward(self, obs, memory):
        a = self.current(obs).tanh()
        b = self.recall(memory).tanh()
        # Interact in both directions, sharing the relation and its transpose.
        left = a * self.couple(b).sigmoid()
        right = b * (a @ self.couple.weight).sigmoid()
        code = self.reduce(a + b + left + right).tanh().reshape(-1, 8, 8)
        return self.value(code).squeeze(-1), code


def fit(batch, seed, history):
    obs, memory, gains, valid = batch
    if not history:
        memory = torch.zeros_like(memory)
    torch.manual_seed(seed)
    net = MethodNet().to(obs.device)
    optim = torch.optim.AdamW(net.parameters(), lr=.003)
    losses = []
    for epoch in range(30):
        for idx in torch.randperm(len(obs), device=obs.device).split(512):
            scores, _ = net(obs[idx], memory[idx])
            loss = ((scores - gains[idx]).square() * valid[idx]).sum() / valid[idx].sum()
            optim.zero_grad(set_to_none=True)
            loss.backward()
            optim.step()
        if epoch in (0, 9, 19, 29):
            with torch.no_grad():
                pred, _ = net(obs, memory)
                losses.append((((pred - gains).square() * valid).sum() / valid.sum()).item())
    return net.cpu().state_dict(), losses


def main():
    ap = ArgumentParser()
    ap.add_argument('--device', default='cpu')
    ap.add_argument('--out', type=Path, required=True)
    args = ap.parse_args()
    torch.set_num_threads(1)
    args.out.mkdir(parents=True, exist_ok=False)
    manifest = dict(methods=METHODS, splits=SPLITS, seeds=INITIALIZATIONS,
                    device=torch.cuda.get_device_name() if args.device == 'cuda' else 'cpu',
                    torch=str(torch.__version__), epochs=30, losses={}, tasks={},
                    source={p.name: digest(p) for p in Path(__file__).parent.glob('*.py')
                            if p.name in ('fit_methods.py', 'method_memory.py', 'curiosity.py',
                                          'hrem.py', 'hrem_tasks.py', 'world.py')})
    weights = {}
    for split in SPLITS:
        train, _ = partition(split)
        examples = training_examples(train, split + 270)
        batch = [torch.tensor(v, device=args.device, dtype=torch.float32) for v in zip(*examples)]
        manifest['tasks'][split] = dict(train=train, contexts=len(batch[0]),
                                        valid=int(batch[-1].sum().item()))
        for seed in INITIALIZATIONS:
            for memory in (False, True):
                name = f'{split}-{seed}-{int(memory)}'
                weights[name], manifest['losses'][name] = fit(batch, seed, memory)
                print(name, manifest['losses'][name][-1], flush=True)
    torch.save(weights, args.out / 'weights.pt')
    manifest['weights'] = digest(args.out / 'weights.pt')
    (args.out / 'fit.json').write_text(json.dumps(manifest, allow_nan=False, indent=2), encoding='utf8')
    print('Completed', len(weights), flush=True)


if __name__ == '__main__':
    main()

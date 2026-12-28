"""Fit the DD2 short-horizon controller to causal frozen V5 features, not frame indices.

Usage: python train_dd2_apprentice.py samples.bin policy.bin
Only PyTorch is required. The loss below measures imitation fit, not generalization.
"""
import argparse
import struct
from pathlib import Path

import torch
from torch import nn
from torch.nn import functional as F

FEATURES = 1600
HORIZON = 8
BUTTONS = (1, 2, 16, 32, 64, 128)


def export(path, model, mean, scale):
    with path.open('wb') as out:
        out.write(b'DD2HEAD1')
        for tensor in (mean, scale, *model.parameters()):
            flat = tensor.detach().cpu().reshape(-1)
            for part in flat.split(16384):
                out.write(struct.pack(f'<{part.numel()}f', *part.tolist()))


def train(path, output, steps):
    torch.manual_seed(73)
    device = 'cuda' if torch.cuda.is_available() else 'cpu'
    torch.set_num_threads(4)
    raw = torch.frombuffer(bytearray(path.read_bytes()), dtype=torch.uint8)
    rows = raw.view(-1, FEATURES * 4 + HORIZON)
    x = rows[:, :-HORIZON].contiguous().view(torch.float32).to(device)
    m = rows[:, -HORIZON:].long().to(device)
    y = ((m[:, :, None] & torch.tensor(BUTTONS, device=device)) != 0).float().flatten(1)
    assert torch.isfinite(x).all() and len(x) > 0
    mean = x.mean(0)
    scale = x.std(0, unbiased=False).clamp_min(0.006).reciprocal()
    x = ((x - mean) * scale).clamp(-6, 6)
    # Previous buttons supply rhythm. Keep them weaker than observed visual evidence.
    scale[-384:] *= 0.5
    x[:, -384:] *= 0.5
    model = nn.Sequential(nn.Linear(FEATURES, 384), nn.ReLU(), nn.Linear(384, 256),
                          nn.ReLU(), nn.Linear(256, HORIZON * len(BUTTONS))).to(device)
    opt = torch.optim.AdamW(model.parameters(), lr=0.002, weight_decay=0.01)
    print(f'rows={len(x)} parameters={sum(p.numel() for p in model.parameters())} {device=}')
    best = (float('inf'), float('inf'))
    for i in range(steps):
        if i in (500, 1200, 2200):
            for group in opt.param_groups:
                group['lr'] *= 0.45
        logits = model(x)
        margin = logits * (2 * y - 1)
        errors = (margin <= 0).any(dim=1)
        # Emphasize rare failures without discarding the other samples.
        loss = F.softplus(1.5 - margin).mean()
        if i % 50 == 0 or i == steps - 1:
            stats = int(errors.sum()), float(loss.detach())
            worst = float(margin.min().detach())
            if stats < best:
                best = stats
                export(output, model, mean, scale)
            if i % 250 == 0 or not stats[0] or i == steps - 1:
                print(f'step={i} wrong_chunks={stats[0]} loss={stats[1]:.7f} min_margin={worst:.3f}', flush=True)
            if worst > 2:
                break
        opt.zero_grad(set_to_none=True)
        loss.backward()
        opt.step()
    print(f'best_wrong={best[0]} of {len(x)}; training set only', flush=True)
    if best[0]:
        print('inspect ambiguous examples', errors.nonzero().flatten()[:25].tolist())


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('samples', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--steps', type=int, default=3000)
    args = parser.parse_args()
    train(args.samples, args.output, args.steps)

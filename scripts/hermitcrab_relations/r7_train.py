"""R7-A/C frozen backbone, supervised relation branch and same-budget controls."""
import argparse
import json
from pathlib import Path
from random import Random
from statistics import mean

import torch
from torch import nn
from torch.nn import functional as F

from backbone import digest
from r7_tasks import LABELS

SEEDS = (7301, 7351, 7393)
ARMS = ('pair_only', 'hce_effect', 'joint')
EPOCHS = 16
BATCH = 4096


class Branch(nn.Module):
    def __init__(self):
        super().__init__()
        self.encode = nn.Sequential(nn.Linear(320, 256), nn.LayerNorm(256), nn.GELU(),
                                    nn.Linear(256, 128), nn.GELU(), nn.Linear(128, 64))
        self.compare = nn.Sequential(nn.Linear(128, 128), nn.GELU(), nn.Linear(128, len(LABELS)))
        self.reject = nn.Linear(64, 1)

    def classify(self, u, v):
        return self.compare(torch.cat(((u-v).abs(), u*v), 1))


def normalized(x, train):
    ids = torch.unique(train[:, :2].flatten())
    std, center = torch.std_mean(x[ids], dim=0)
    scale = std.clamp_min(.0001)
    return ((x-center)/scale).clamp(-8, 8), center, scale


def train_one(x, pairs, gold, seed, mode, epochs):
    torch.manual_seed(seed)
    net = Branch().to(x.device)
    opt = torch.optim.AdamW(net.parameters(), lr=.002, weight_decay=.01)
    steps = (len(pairs) + BATCH-1) // BATCH
    schedule = torch.optim.lr_scheduler.CosineAnnealingLR(opt, steps*epochs, eta_min=.0001)
    curve = []
    for epoch in range(epochs):
        total = torch.zeros(3, device=x.device)
        for idx in torch.randperm(len(pairs), device=x.device).split(BATCH):
            a, b, label = pairs[idx].unbind(1)
            ids = torch.cat((a, b))
            z = net.encode(x[ids])
            u, v = z.chunk(2)
            logits = net.classify(u, v)
            pair = F.cross_entropy(logits, label)
            # Each column is p(output | input); the oracle never supplies matrix weights.
            target = gold[ids]
            effect = F.cross_entropy(z.view(-1, 8, 8), target, ignore_index=-1)
            reject = F.binary_cross_entropy_with_logits(net.reject(z).flatten(), (target[:, 0] < 0).float())
            loss = pair if mode == 'pair_only' else pair + effect + .5 * reject
            opt.zero_grad(set_to_none=True)
            loss.backward()
            torch.nn.utils.clip_grad_norm_(net.parameters(), 2.)
            opt.step()
            schedule.step()
            total += torch.stack((pair, effect, reject)).detach() * len(idx)
        curve.append((total / len(pairs)).tolist())
        if epoch in (0, 3, 7, epochs-1):
            print(mode, seed, epoch+1, curve[-1], flush=True)
    if not torch.isfinite(total).all():
        raise ValueError('non-finite loss')
    return net.eval(), curve


def rate(mask):
    return mask.double().mean().item()


@torch.no_grad()
def evaluate(net, x, groups, gold, with_effect):
    scores = {}
    z = torch.cat([net.encode(v) for v in x.split(4096)])
    maps = z.view(-1, 8, 8).argmax(1)
    rejected = net.reject(z).flatten() > 0
    for tag, rows in groups.items():
        if tag.startswith('train/'):
            continue
        a, b, labels = rows.unbind(1)
        pred = net.classify(z[a], z[b]).argmax(1)
        out = dict(category=rate(pred == labels), equivalence=rate((pred == 0) == (labels == 0)))
        for j, label in enumerate(LABELS):
            mask = labels == j
            if mask.any():
                out['recall_' + label] = rate(pred[mask] == j)
        scores[tag] = out
    if not with_effect:
        return scores
    for split in ('entity', 'wording', 'cross'):
        ids = torch.unique(torch.cat([groups[split+'/'+a][:, :2].flatten() for a in ('A', 'C')]))
        valid = ids[gold[ids, 0] >= 0]
        invalid = ids[gold[ids, 0] < 0]
        right = (maps[valid] == gold[valid]) & ~rejected[valid, None]
        out = dict(endpoint=rate(right), whole=rate(right.all(1)), reject=rate(rejected[invalid]),
                   false_reject=rate(rejected[valid]))
        # Novel ordered compositions; no composition labels were trained on.
        rng = Random(99167)
        paths = torch.tensor([rng.sample(range(len(valid)), 6) for _ in range(512)], device=x.device)
        truth = pred = torch.arange(8, device=x.device).expand(len(paths), -1)
        ok = torch.ones(len(paths), dtype=torch.bool, device=x.device)
        for step, col in enumerate(paths.T, 1):
            op = valid[col]
            truth = gold[op].gather(1, truth)
            pred = maps[op].gather(1, pred)
            ok &= ~rejected[op]
            if step in (2, 4, 6):
                out[f'chain{step}'] = rate((pred == truth) & ok[:, None])
        scores[split+'/effects'] = out
    return scores


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--data', type=Path, required=True)
    p.add_argument('--out', type=Path, required=True)
    p.add_argument('--device', default='cuda')
    args = p.parse_args()
    torch.set_num_threads(2)
    args.out.mkdir(parents=True, exist_ok=False)
    manifest = json.loads((args.data / 'data.json').read_text(encoding='utf8'))
    if manifest['features'] != digest(args.data / 'features.pt') or manifest['source'] != digest(Path(__file__).with_name('r7_tasks.py')):
        raise ValueError('dataset changed')
    data = torch.load(args.data / 'features.pt', weights_only=True, map_location='cpu')
    groups = {k: v.to(args.device) for k, v in data['pairs'].items()}
    train = torch.cat([groups['train/A'], groups['train/C']])
    x, center, scale = normalized(data['x'].to(args.device), train)
    gold = data['gold'].to(args.device)
    info = dict(data=digest(args.data / 'data.json'), source=digest(Path(__file__)), epochs=EPOCHS,
                batch=BATCH, device=torch.cuda.get_device_name() if x.is_cuda else 'cpu',
                pairs=len(train), seeds=SEEDS, runs=[])
    for seed in SEEDS:
        for mode in ARMS:
            inp = x.clone()
            if mode == 'hce_effect':
                inp[:, 256:] = 0
            net, curve = train_one(inp, train, gold, seed, mode, EPOCHS)
            file = args.out / f'{mode}-{seed}.pt'
            torch.save(dict(weights=net.state_dict(), center=center, scale=scale, seed=seed, mode=mode), file)
            scores = evaluate(net, inp, groups, gold, mode != 'pair_only')
            info['runs'].append(dict(mode=mode, seed=seed, curve=curve, scores=scores, sha=digest(file)))
            print('saved', file.name, 'cross/C', scores['cross/C']['category'], flush=True)
            (args.out / 'progress.json').write_text(json.dumps(info, allow_nan=False), encoding='utf8')
    info['means'] = {}
    for mode in ARMS:
        values = [r['scores'] for r in info['runs'] if r['mode'] == mode]
        info['means'][mode] = {tag: {m: mean(row[tag][m] for row in values) for m in metrics}
                               for tag, metrics in values[0].items()}
    (args.out / 'report.json').write_text(json.dumps(info, indent=2, allow_nan=False), encoding='utf8')
    print('R7 complete', len(info['runs']))


if __name__ == '__main__':
    main()

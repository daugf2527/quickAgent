"""R7-B: paired tests of context differences, lexical slots and consistency."""
from argparse import ArgumentParser
import json
from pathlib import Path
from statistics import mean

import torch
from torch import nn
from torch.nn import functional as F

from backbone import digest
from r7_train import BATCH, EPOCHS, SEEDS, Branch, evaluate, normalized
from r7b_encode import MANIFEST

ARMS = ('whole', 'order', 'delta', 'pieces', 'consistent')
BASE_SHA = '2ba9c13202e7489b6f840b1f10e854ff79e94036128124c8aa3fb7a13eb23ab4'


def load(folder, device):
    info = json.loads((folder / 'meta.json').read_text(encoding='utf8'))
    if info['original'] != MANIFEST or digest(folder / 'input.pt') != info['features']:
        raise ValueError('invalid cache')
    for name, sha in info['code'].items():
        if digest(Path(__file__).with_name(name)) != sha:
            raise ValueError('encoder code mismatch: ' + name)
    data = torch.load(folder / 'input.pt', weights_only=True, map_location='cpu')
    pairs = {tag: rows.to(device) for tag, rows in data.pop('pairs').items()}
    return {name: value.to(device) for name, value in data.items()}, pairs


def inputs(data, train, mode):
    x = data['x']
    extra = data['delta']
    if mode == 'whole':
        extra = torch.zeros_like(extra)
    elif mode == 'order':
        extra = extra.gather(1, data['order'].unsqueeze(-1).expand_as(extra))
    elif mode == 'pieces':
        extra = data['pieces']
    elif mode not in ('delta', 'consistent'):
        raise ValueError(mode)
    return normalized(torch.cat((x, extra.flatten(1)), dim=1), train)


def network():
    model = Branch()
    model.encode[0] = nn.Linear(5*320, 256)
    return model


def fit(x, pairs, gold, seed, arm):
    torch.manual_seed(seed)
    model = network().to(x.device)
    opt = torch.optim.AdamW(model.parameters(), lr=.002, weight_decay=.01, foreach=True)
    n = (len(pairs) + BATCH - 1) // BATCH
    schedule = torch.optim.lr_scheduler.CosineAnnealingLR(opt, EPOCHS*n, eta_min=.0001)
    curve = []
    for epoch in range(EPOCHS):
        total = torch.zeros(4, device=x.device)
        for ids in torch.randperm(len(pairs), device=x.device).split(BATCH):
            a, b, label = pairs[ids].unbind(1)
            rows = torch.cat((a, b))
            z = model.encode(x[rows])
            u, v = z.chunk(2)
            cls = F.cross_entropy(model.classify(u, v), label)
            target = gold[rows]
            effect = F.cross_entropy(z.view(-1, 8, 8), target, ignore_index=-1)
            reject = F.binary_cross_entropy_with_logits(model.reject(z).flatten(), (target[:, 0] < 0).float())
            # Contrast per-input behavior, not the raw matrix entries. Similar
            # predicates can still disagree on a subset of the eight states.
            align = z.new_zeros(())
            if arm == 'consistent':
                pu, pv = z.view(-1, 8, 8).softmax(1).chunk(2)
                agreement = (pu * pv).sum(1)
                ta, tb = target.chunk(2)
                valid = (ta >= 0) & (tb >= 0)
                align = ((agreement - (ta == tb).float()).square() * valid).sum() / valid.sum().clamp_min(1)
            loss = cls + effect + .5*reject + align
            opt.zero_grad(set_to_none=True)
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 2.)
            opt.step()
            schedule.step()
            total += torch.stack((cls, effect, reject, align)).detach() * len(ids)
        curve.append((total / len(pairs)).tolist())
    if not torch.isfinite(total).all():
        raise RuntimeError('non-finite loss')
    return model.eval(), curve


def assess(model, x, pairs, gold, effects=True):
    # Reuse the exact evaluator, renaming the new split only for its hardcoded chain loop.
    scores = evaluate(model, x, pairs, gold, effects)
    if effects:
        replay = {k: v for k, v in pairs.items() if k.startswith(('entity/', 'wording/'))}
        replay.update({'cross/'+arm: pairs['fresh/'+arm] for arm in ('A', 'C')})
        scores['fresh/effects'] = evaluate(model, x, replay, gold, True)['cross/effects']
    return scores


def prior_runs(folder, data, pairs):
    if digest(folder / 'report.json') != BASE_SHA:
        raise ValueError('unexpected R7 baseline report')
    report = json.loads((folder / 'report.json').read_text(encoding='utf8'))
    for row in report['runs']:
        mode, seed = row['mode'], row['seed']
        path = folder / f'{mode}-{seed}.pt'
        if digest(path) != row['sha']:
            raise ValueError('baseline changed')
        saved = torch.load(path, map_location=data['x'].device, weights_only=True)
        x = ((data['x'] - saved['center'])/saved['scale']).clamp(-8, 8)
        if mode == 'hce_effect':
            x[:, 256:] = 0
        model = Branch().to(x.device).eval()
        model.load_state_dict(saved['weights'])
        scores = assess(model, x, pairs, data['gold'], mode != 'pair_only')
        if any(scores[k] != v for k, v in row['scores'].items()):
            raise RuntimeError('prior scores changed')
        yield dict(arm='prior_'+mode, seed=seed, scores=scores, sha=row['sha'])


def main():
    p = ArgumentParser()
    for key in ('data', 'prior', 'out'):
        p.add_argument('--'+key, type=Path, required=True)
    p.add_argument('--device', default='cuda')
    args = p.parse_args()
    torch.set_num_threads(2)
    args.out.mkdir(parents=True, exist_ok=False)
    data, pairs = load(args.data, args.device)
    train = torch.cat([pairs['train/A'], pairs['train/C']])
    runs = list(prior_runs(args.prior/'fit', data, pairs))
    print('verified prior checkpoints', len(runs), flush=True)
    for arm in ARMS:
        x, center, scale = inputs(data, train, arm)
        for seed in SEEDS:
            net, curve = fit(x, train, data['gold'], seed, arm)
            path = args.out / f'{arm}-{seed}.pt'
            torch.save(dict(weights=net.state_dict(), center=center, scale=scale, seed=seed, arm=arm), path)
            scores = assess(net, x, pairs, data['gold'])
            runs.append(dict(arm=arm, seed=seed, scores=scores, curve=curve, sha=digest(path)))
            print('saved', path.name, scores['fresh/C']['equivalence'], flush=True)
            (args.out/'progress.json').write_text(json.dumps(runs, allow_nan=False), encoding='utf8')
    means = {}
    for arm in sorted({r['arm'] for r in runs}):
        group = [r['scores'] for r in runs if r['arm'] == arm]
        means[arm] = {t: {k: mean(s[t][k] for s in group) for k in metrics} for t, metrics in group[0].items()}
    report = dict(seeds=SEEDS, arms=ARMS, epochs=EPOCHS, batch=BATCH, pairs=len(train), runs=runs, means=means,
                  prior=BASE_SHA, cache=digest(args.data/'meta.json'), code=digest(Path(__file__)),
                  device=torch.cuda.get_device_name() if x.is_cuda else 'cpu')
    (args.out/'report.json').write_text(json.dumps(report, allow_nan=False), encoding='utf8')
    print('R7B complete', len(runs))


if __name__ == '__main__':
    main()

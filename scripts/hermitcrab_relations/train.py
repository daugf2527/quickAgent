"""Equal-oracle-budget R1. Run with --root pointing to the HermitCrab training checkout."""
import argparse
import json
import random
import time
from pathlib import Path

import torch
from torch import nn
from torch.nn import functional as F

from backbone import features, digest
from world import ACTIONS, N, alternate, execute, pool, programs, signature

MODES = ('original', 'uniform', 'shortest', 'curious')
BATCH = 8
ROUNDS = 16
UPDATES = 16
SEEDS = (11, 29, 47, 71, 101)


class OperatorHead(nn.Module):
    """One shared text-to-operator projection; columns = source states."""
    def __init__(self, width):
        super().__init__()
        self.readout = nn.Linear(width, N * N)

    def forward(self, h):
        v = self.readout(h).view(-1, N, N)
        # Positive rational scores: keep gradients even for initially missed branches.
        raw = (1.0 + v * torch.rsqrt(1.0 + v.square())).square()
        return raw / raw.sum(1, keepdim=True).clamp_min(1e-12)


def codes(paths, device):
    length = max(map(len, paths))
    return torch.tensor([p + (len(ACTIONS),) * (length - len(p)) for p in paths], device=device)


def compose(ops, seq):
    table = torch.cat((ops, torch.eye(N, device=ops.device)[None]))
    result = table[seq[:, 0]]
    for i in range(1, seq.shape[1]):
        result = torch.bmm(table[seq[:, i]], result)
    return result


def predict(ops, seq, x):
    p = compose(ops, seq)
    return p.gather(2, x[:, None, None].expand(-1, N, 1)).squeeze(-1)


def objective(p, y):
    # Proper multiclass Brier loss: reward the observed endpoint and exclude
    # all incompatible outcomes for this input. Never assume a unique preimage.
    target = F.one_hot(y, N).float()
    return (p - target).square().sum(-1).mean()


@torch.no_grad()
def ask(mode, model, h, seq, x, lengths, available, generator):
    # No labels, oracle calls, or test performance enter the acquisition function.
    noise = torch.rand(len(x), device=h.device, generator=generator)
    if mode == 'shortest':
        scores = -lengths + noise
    elif mode == 'curious':
        # Uncertainty of a complete experiment discounted by attribution ambiguity.
        # A confident one-step prediction can lose to an uncertain longer chain.
        p = predict(model(h), seq, x)
        scores = (1 - p.square().sum(1)) / lengths.sqrt() + 0.01 * noise
    else:
        scores = noise
    return scores.masked_fill(~available, -torch.inf).topk(BATCH).indices


class Exam:
    def __init__(self, paths, device, oracle=signature):
        self.oracle = oracle
        self.paths = paths
        self.seq = codes(paths, device)
        self.expected = torch.tensor([oracle(p) for p in paths], device=device)

    @torch.no_grad()
    def evaluate(self, ops, details=False):
        result = compose(ops, self.seq).argmax(1)
        good = result == self.expected
        scores = {'endpoint': good.float().mean().item(), 'whole_map': good.all(1).float().mean().item()}
        if details:
            alt = [alternate(p) for p in self.paths]
            reference = torch.tensor([self.oracle(p) for p in alt], device=result.device)
            other = compose(ops, codes(alt, result.device)).argmax(1)
            same = (reference == self.expected).all(1)
            guessed = (result == other).all(1)
            # A collision at a single start state is not equality on the domain.
            partial = ~same & (reference == self.expected).any(1)
            for key, mask in [('equivalent', same), ('order_sensitive', ~same), ('partial', partial)]:
                if not mask.any():
                    raise ValueError('missing class in exchange test')
                scores[key + '_n'] = int(mask.sum())
                scores[key] = (guessed[mask] == same[mask]).float().mean().item()
            scores['both_maps'] = (good.all(1) & (other == reference).all(1)).float().mean().item()
        return scores


def fit(h, seed, mode, roots, validation, out):
    torch.manual_seed(seed)
    generator = torch.Generator(device=h.device).manual_seed(seed)
    model = OperatorHead(h.shape[1]).to(h.device)
    opt = torch.optim.AdamW(model.parameters(), lr=0.015, weight_decay=0.001)
    candidates = pool(roots, mode != 'original')
    paths, starts = zip(*candidates)
    seq = codes(paths, h.device)
    x = torch.tensor(starts, device=h.device)
    lengths = torch.tensor(list(map(len, paths)), dtype=torch.float32, device=h.device)
    available = torch.ones_like(x, dtype=torch.bool)
    history, questions = [], []
    labels = []
    start = time.perf_counter()
    for step in range(ROUNDS):
        ids = ask(mode, model, h, seq, x, lengths, available, generator)
        if not available[ids].all():
            raise ValueError('query pool exhausted')
        available[ids] = False
        for i in ids.tolist():
            path, state = candidates[i]
            y = execute(path, state)
            questions.append((path, state, y))
            labels.append(y)
        sampled = torch.cat((sampled, ids)) if step else ids
        y = torch.tensor(labels, device=h.device)
        for _ in range(UPDATES):
            opt.zero_grad(set_to_none=True)
            loss = objective(predict(model(h), seq[sampled], x[sampled]), y)
            loss.backward()
            opt.step()
        if not torch.isfinite(loss):
            raise ValueError('nonfinite loss')
        if (step + 1) % 2 == 0:
            history.append({'queries': len(questions), **validation.evaluate(model(h))})
    with torch.no_grad():
        ops = model(h).detach().cpu()
    elapsed = time.perf_counter() - start
    stem = out / f'{mode}-{seed}'
    stem.with_suffix('.json').write_text(json.dumps(questions))
    torch.save({'head': model.cpu().state_dict(), 'operators': ops}, stem.with_suffix('.pt'))
    return {'seed': seed, 'mode': mode, 'seconds': round(elapsed, 3), 'curve': history,
            'single_step': sum(len(p) == 1 for p, _, _ in questions), 'loss': loss.item()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--root', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--device', default='cuda')
    args = parser.parse_args()
    out = args.out
    out.mkdir(parents=True, exist_ok=False)
    torch.set_num_threads(1)
    torch.manual_seed(1)
    h, info = features(args.root, ACTIONS, args.device)
    h = F.normalize(h - h.mean(0), dim=1) * 4
    torch.save(h.cpu(), out / 'features.pt')
    val = Exam(programs(919, (5,), 192), h.device)
    runs = []
    for seed in SEEDS:
        roots = programs(seed, (3, 4), 48)
        for mode in MODES:
            row = fit(h, seed, mode, roots, val, out)
            print(seed, mode, row['seconds'], row['single_step'], row['curve'][-1], flush=True)
            runs.append(row)
    # Blind scores are never computed inside fit, including for early stopping.
    blind = Exam(programs(2309, (6, 8), 512), h.device)
    for row in runs:
        path = out / "{mode}-{seed}.pt".format(**row)
        saved = torch.load(path, map_location=h.device, weights_only=True)
        head = OperatorHead(h.shape[1]).to(h.device)
        head.load_state_dict(saved['head'])
        with torch.no_grad():
            ops = head(h)
        torch.testing.assert_close(ops, saved['operators'])
        row['sha256'] = digest(path)
        row['blind'] = blind.evaluate(ops, details=True)
    info.update(torch=str(torch.__version__), device=str(h.device), actions=ACTIONS, seeds=SEEDS,
                source={p.name: digest(p) for p in Path(__file__).parent.glob('*.py')},
                rounds=ROUNDS, batch=BATCH, updates=UPDATES, roots=48, runs=runs)
    (out / 'report.json').write_text(json.dumps(info, indent=2, ensure_ascii=False), encoding='utf-8')
    print('COMPLETE', len(runs))


if __name__ == '__main__':
    main()

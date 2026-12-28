"""Train R2, bind inferred maps to frozen HCOM1 features, audit on fresh chains."""
import argparse
import json
from pathlib import Path
from random import Random

import torch

from backbone import digest
from curiosity import collect, predict_map
from train import Exam, SEEDS
from world import ACTIONS, N, alternate, execute


# Independent stress environment: each toggle now depends on both other bits.
def observe(domain, op, x):
    if domain == 'stress' and op >= 9:
        target = 1 << ((op + 1) % 3)
        return x ^ target if x & (7 ^ target) == (7 ^ target) else x
    return execute((op,), x)


def rollout(domain, program, x):
    for op in program:
        x = observe(domain, op, x)
    return x


def chain_set():
    # Fresh depths, allow repeated actions, ensure swapped paths stay together.
    rng = Random(38117)
    result = []
    seen = set()
    while len(result) < 512:
        p = tuple(rng.choices(range(len(ACTIONS)), k=rng.choice((7, 9))))
        q = alternate(p)
        if q != p and p not in seen and q not in seen:
            result.append(p)
            seen.update((p, q))
    return result


def train(h, domain, seed, mode, rounds):
    data = collect(len(h), seed, mode == 'curious', lambda a, x: observe(domain, a, x), rounds)
    inferred, uncertain = zip(*(predict_map(s) for s in data))
    # Distill the inferred maps in one closed-form linear solve. No true
    # transitions other than the query ledger may be used in this fit.
    target = torch.nn.functional.one_hot(torch.tensor(inferred), N).transpose(1, 2).double()
    design = torch.cat((h.double(), torch.ones(len(h), 1)), 1)
    weight = torch.linalg.lstsq(design, target.reshape(len(h), -1), driver='gelsd').solution.float()
    ops = (design.float() @ weight).view(-1, N, N)
    torch.testing.assert_close(ops, target.float(), atol=2e-5, rtol=0)
    return weight, data, sum(map(len, uncertain))


def recover(h, weight):
    design = torch.cat((h, torch.ones(len(h), 1)), 1)
    return (design @ weight).view(-1, N, N)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--r1', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    torch.set_num_threads(1)
    out = args.out
    out.mkdir(parents=True, exist_ok=False)
    h = torch.load(args.r1 / 'features.pt', map_location='cpu', weights_only=True)
    parent = json.loads((args.r1 / 'report.json').read_text(encoding='utf8'))
    if list(ACTIONS) != parent['actions'] or h.shape != (12, 64):
        raise ValueError('frozen vocabulary mismatch')
    runs = []
    for domain in ('original', 'stress'):
        for seed in SEEDS:
            for mode in ('random', 'curious'):
                # Fixed budgets; no selection. Shorter runs are prefixes.
                for rounds in (2, 3, 4, 5, 6, 8):
                    w, data, ambiguous = train(h, domain, seed, mode, rounds)
                    stem = f'{domain}-{mode}-{seed}-{rounds}'
                    torch.save({'weight': w, 'samples': data}, out / (stem + '.pt'))
                    runs.append(dict(domain=domain, seed=seed, mode=mode, rounds=rounds,
                                     stem=stem, queries=rounds * len(h), ambiguous=ambiguous))
    # Only after all checkpoints are frozen, examine unseen programs and
    # explicitly track how much of the *unobserved* atomic table was learned.
    chains = chain_set()
    for domain in ('original', 'stress'):
        exam = Exam(chains, h.device, lambda p: tuple(rollout(domain, p, x) for x in range(N)))
        for row in runs:
            if row['domain'] != domain:
                continue
            path = out / (row['stem'] + '.pt')
            saved = torch.load(path, map_location='cpu', weights_only=True)
            ops = recover(h, saved['weight'])
            row['blind'] = exam.evaluate(ops, details=True)
            pred = ops.argmax(1).tolist()
            mistakes = 0
            for i, samples in enumerate(saved['samples']):
                for x, y in enumerate(pred[i]):
                    if x in samples:
                        assert samples[x] == y
                    elif y != observe(domain, i, x):
                        mistakes += 1
            row['unseen_errors'] = mistakes
            row['unseen_count'] = len(h) * (N - row['rounds'])
    # Fixed deployment candidate for the laboratory only, NOT selected on test scores.
    selected = 'original-curious-11-4'
    saved = torch.load(out / (selected + '.pt'), map_location='cpu', weights_only=True)
    artifact = {'actions': ACTIONS, 'features': h.tolist(), 'weight': saved['weight'].tolist(),
                'observations': saved['samples'], 'source': selected, 'hcom1': parent['hcom1'],
                'hce1': parent['hce1'], 'format': 'relation-lab-1'}
    (out / 'adapter.json').write_text(json.dumps(artifact, ensure_ascii=False), encoding='utf8')
    report = {'parent': digest(args.r1 / 'report.json'), 'features': digest(args.r1 / 'features.pt'),
              'source': {p.name: digest(p) for p in Path(__file__).parent.glob('*.py')},
              'runs': runs, 'adapter': digest(out / 'adapter.json')}
    (out / 'report.json').write_text(json.dumps(report, ensure_ascii=False), encoding='utf8')
    print('R2 COMPLETE', len(runs))


if __name__ == '__main__':
    main()

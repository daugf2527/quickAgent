"""Finite HREM1: record predictions before feedback; never expose hidden rules to a policy."""
from functools import lru_cache
from random import Random

from curiosity import BITS, consistent_groups, cover_input, predict_map, uncovered_pairs
from world import N

MODES = ('random', 'cover', 'episode', 'transfer', 'no_history')
OBS = ('round', 'pair_gain', 'ambiguous', 'disagreement', 'min_distance',
       'neighbors', 'predicted_flip', 'similar_effect', 'contrast', 'distinct_effects')
HISTORY = ('last_miss', 'miss_rate', 'miss_distance', 'miss_neighbor', 'last_revision',
           'changed_here', 'old_misses_here', 'miss_streak')


@lru_cache(maxsize=65536)
def estimate(items):
    s = dict(items)
    values, ambiguous = predict_map(s)
    scores = [0.] * N
    sizes = []
    for bit in BITS:
        groups = consistent_groups(s, bit)
        for i, fs in enumerate(groups):
            if i == 2:
                break
            if not i:
                sizes.append(len(fs))
            for x in range(N):
                p = sum((f >> x) & 1 for f in fs) / len(fs)
                scores[x] += (1. if not i else .15) * p * (1 - p)
    return values, frozenset(ambiguous), tuple(scores), tuple(sizes)


def snapshot(samples):
    return estimate(tuple(sorted(samples.items())))


def record(samples, events, x, method, oracle):
    if x not in range(N) or x in samples:
        raise ValueError('invalid or repeated query')
    before, _, _, sizes = snapshot(samples)
    pred = before[x] if samples else None
    y = oracle(x)
    if y not in range(N):
        raise ValueError('invalid outcome')
    samples[x] = y
    after = snapshot(samples)[0]
    events.append(dict(step=len(events) + 1, method=method, x=x, prediction=pred, actual=y,
                       miss=pred is not None and pred != y, hypotheses=list(sizes),
                       before=list(before), after=list(after),
                       revised=[i for i in range(N) if before[i] != after[i]]))


def replay(events):
    samples, rebuilt = {}, []
    for e in events:
        record(samples, rebuilt, e['x'], e['method'], lambda _: e['actual'])
        if rebuilt[-1] != e:
            raise ValueError('inconsistent event')
    return samples


def features(samples, events, x, history=True):
    values, ambiguous, scores, _ = snapshot(samples)
    effects = {i: i ^ y for i, y in samples.items()}
    near = [v for i, v in effects.items() if (x ^ i).bit_count() == 1]
    effect = values[x] ^ x
    row = [len(samples) / N, uncovered_pairs(x, samples) / 3, x in ambiguous, scores[x],
           min((x ^ i).bit_count() for i in samples) / 3, len(near) / 3, bool(effect),
           sum(v == effect for v in near) / 3, len(set(near)) / 3, len(set(effects.values())) / N]
    if not history:
        return row + [0.] * len(HISTORY)
    misses = [e for e in events if e['miss']]
    distance = (x ^ misses[-1]['x']).bit_count() if misses else 0
    last = events[-1]
    return row + [last['miss'], len(misses) / len(events), distance / 3, distance == 1,
                  len(last['revised']) / N, x in last['revised'],
                  sum(x in e['revised'] for e in misses) / N,
                  len(events) > 1 and last['miss'] and events[-2]['miss']]


def choose(mode, samples, events, rng, scorer=None):
    choices = [x for x in range(N) if x not in samples]
    if mode == 'random':
        return rng.choice(choices), 'random'
    if mode == 'cover' or mode == 'episode':
        if mode == 'episode' and events[-1]['miss']:
            # Test a one-bit change near the counterexample, not a distant state.
            anchor = events[-1]['x']
            neighbors = [x for x in choices if (x ^ anchor).bit_count() == 1]
            if neighbors:
                scores = snapshot(samples)[2]
                x = max(neighbors, key=lambda i: (uncovered_pairs(i, samples), scores[i], rng.random()))
                return x, 'isolate'
        return cover_input(samples, rng), 'coverage' if any(uncovered_pairs(x, samples) for x in choices) else 'split'
    if mode not in ('transfer', 'no_history') or scorer is None:
        raise ValueError('missing trained policy')
    rows = [features(samples, events, x, mode == 'transfer') for x in choices]
    scores = scorer(rows)
    idx = max(range(len(choices)), key=lambda i: (scores[i], rng.random()))
    return choices[idx], mode


def episode(mode, oracle, seed, budget, scorer=None, prefix=()):
    if not 1 <= max(1, len(prefix)) <= budget <= N:
        raise ValueError('invalid budget')
    samples, events = {}, []
    rng = Random(seed)
    for i in range(budget):
        if i < len(prefix):
            x, method = prefix[i], 'forced'
        elif not i:
            x, method = rng.randrange(N), 'initial'
        else:
            x, method = choose(mode, samples, events, rng, scorer)
        record(samples, events, x, method, oracle)
    return events

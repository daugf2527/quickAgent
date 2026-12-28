"""Counterfactual learner for deterministic, fully observed three-bit state.

An effect predicate describes which inputs flip one output bit, NOT which
word to look for. All 256 Boolean functions are initially possible per bit.
"""
from random import Random

from world import N

BITS = (1, 2, 4)


def support(predicate):
    # Paired interventions x vs x^bit isolate dependence, including XOR.
    return tuple(b for b in BITS if any(
        (predicate >> x ^ predicate >> (x ^ b)) & 1 for x in range(N)))


BY_SIZE = tuple(tuple(f for f in range(1 << N) if len(support(f)) == k) for k in range(4))


def consistent_groups(samples, bit):
    mask = sum(1 << x for x in samples)
    signal = sum(1 << x for x, y in samples.items() if (x ^ y) & bit)
    for group in BY_SIZE:
        possible = [f for f in group if f & mask == signal]
        if possible:
            yield possible


def predict_map(samples):
    """Point estimate plus agreement mask under the smallest consistent support.

    Agreement is provisional: a later counterexample can force a larger support.
    """
    values = list(range(N))
    ambiguous = set()
    for bit in BITS:
        candidates = next(consistent_groups(samples, bit))
        for x in range(N):
            n = sum((f >> x) & 1 for f in candidates)
            if 0 < n < len(candidates):
                ambiguous.add(x)
            if 2 * n > len(candidates):
                values[x] ^= bit
    return tuple(values), ambiguous


def next_input(samples, rng, active):
    choices = [x for x in range(N) if x not in samples]
    if not choices:
        raise ValueError('already covered the whole domain')
    if not active:
        return rng.choice(choices)
    # Prefer experiments that separate competing minimal explanations. Also
    # challenge a unanimous explanation against the next complexity class.
    scores = {x: 0.0 for x in choices}
    for bit in BITS:
        groups = consistent_groups(samples, bit)
        for weight, fs in zip((1., 0.15), groups):
            for x in choices:
                p = sum((f >> x) & 1 for f in fs) / len(fs)
                scores[x] += weight * p * (1 - p)
    return max(choices, key=lambda x: (scores[x], rng.random()))


def uncovered_pairs(x, observed):
    """Number of pairs of state coordinates not previously observed together."""
    return sum(all((x ^ old) & mask for old in observed) for mask in (3, 5, 6))


def cover_input(samples, rng):
    # Maximise pair coverage first; randomise ties (no access to labels).
    # Once pairs are covered, let residual hypothesis disagreement choose.
    scores = {x: uncovered_pairs(x, samples) for x in range(N) if x not in samples}
    if max(scores.values(), default=0) == 0:
        return next_input(samples, rng, True)
    return max(scores, key=lambda x: (scores[x], rng.random()))


def collect(count, seed, active, oracle, rounds, *, cover=False):
    # Same first probe for every paired arm. Balance coverage of actions.
    if not 1 <= rounds <= N:
        raise ValueError('rounds outside state space')
    data = [{} for _ in range(count)]
    rng = Random(seed)
    for i in range(rounds):
        for op, samples in enumerate(data):
            if not i:
                x = rng.randrange(N)
            elif cover:
                x = cover_input(samples, rng)
            else:
                x = next_input(samples, rng, active)
            y = oracle(op, x)
            if not 0 <= y < N:
                raise ValueError('invalid observation')
            samples[x] = y
    return data


def backward_exclusions(samples, output_set):
    """Strict contrapositive on observed transitions only. Never infer the converse."""
    # If input was in this set, its result necessarily belonged to output_set.
    # An observation outside output_set rules out every such input.
    return {x for x, y in samples.items() if y in output_set}

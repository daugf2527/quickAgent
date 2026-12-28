"""HREM1 source/target split and training examples; an action flips one of three bits."""
from itertools import combinations
from random import Random

from curiosity import BITS, support
from hrem import features, record, snapshot
from world import N


def family(f):
    if len(support(f)) == 1:
        return 'simple'
    if f.bit_count() in (1, 7):
        return 'rare'
    if len(support(f)) == 2 and f.bit_count() in (2, 6):
        return 'pair'
    return 'other'


def split():
    # Never split a condition and its complement across source and target.
    rng = Random(4083)
    source, target = [], {}
    for name in ('simple', 'pair', 'rare', 'other'):
        group = [f for f in range(1, 128) if family(f) == name]
        rng.shuffle(group)
        cut = max(1, len(group) // 3)
        target[name] = [v for f in group[:cut] for v in (f, 255 ^ f)]
        source.extend(v for f in group[cut:] for v in (f, 255 ^ f))
    return source, target


def table(f, bit):
    return tuple(x ^ bit if (f >> x) & 1 else x for x in range(N))


def lessons(source):
    # Source tasks alone may be exhaustively labeled. Compare candidate gains
    # within the SAME partial ledger, including regressions at other inputs.
    rng = Random(54721)
    for f in source:
        truth = table(f, rng.choice(BITS))
        for k in range(1, 6):
            for subset in combinations(range(N), k):
                samples, events = {}, []
                for x in rng.sample(subset, k):
                    record(samples, events, x, 'source', truth.__getitem__)
                before = snapshot(samples)[0]
                rows, gains = [], []
                for x in range(N):
                    if x in samples:
                        continue
                    rows.append(features(samples, events, x))
                    after = snapshot({**samples, x: truth[x]})[0]
                    gains.append(sum(int(a == t) - int(b == t) for a, b, t in zip(after, before, truth)))
                avg = sum(gains) / len(gains)
                for row, gain in zip(rows, gains):
                    yield row, gain - avg


def exam_world(seed, correction=False):
    rng = Random(seed)
    _, target = split()
    world, prefixes = [], []
    names = ('pair', 'rare') * 6 if correction else tuple(target) * 3
    for name in names:
        options = [(f, bit) for f in target[name] for bit in BITS if table(f, bit) not in world]
        f, bit = rng.choice(options)
        rule = table(f, bit)
        world.append(rule)
        if correction:
            # First two probes are charged. Different effects force the same
            # wrong constant-effect prediction in every arm at probe two.
            x = rng.randrange(N)
            y = rng.choice([i for i in range(N) if (i ^ rule[i]) != (x ^ rule[x])])
            prefixes.append((x, y))
        else:
            prefixes.append(())
    return world, prefixes

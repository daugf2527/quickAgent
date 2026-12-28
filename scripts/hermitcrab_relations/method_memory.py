"""R5 method proposals. No hidden transition table is available here."""
from functools import lru_cache
from random import Random

from curiosity import BITS, cover_input, uncovered_pairs
from hrem import record, snapshot
from hrem_tasks import family, table
from world import N

METHODS = ('cover', 'isolate', 'disagree', 'commute', 'contrapositive',
           'symmetry', 'converge', 'counterexample')
FAMILIES = ('simple', 'pair', 'rare', 'other')
MARGIN = .10


def partition(seed):
    rng = Random(seed)
    train, test = {}, {}
    for kind in FAMILIES:
        pool = [f for f in range(1, 128) if family(f) == kind]
        rng.shuffle(pool)
        cut = max(1, len(pool) // 3)
        for dst, group in ((train, pool[cut:]), (test, pool[:cut])):
            dst[kind] = [v for f in group for v in (f, f ^ 255)]
    return train, test


def world_for(test, seed, correction):
    rng = Random(seed)
    world, prefixes = [], []
    for name in (('pair', 'rare') * 6 if correction else FAMILIES * 3):
        choices = [table(f, b) for f in test[name] for b in BITS]
        rule = rng.choice([r for r in choices if r not in world])
        world.append(rule)
        prefix = ()
        if correction:
            x = rng.randrange(N)
            y = rng.choice([i for i in range(N) if i ^ rule[i] != x ^ rule[x]])
            prefix = (x, y)
        prefixes.append(prefix)
    return world, prefixes


@lru_cache(maxsize=32768)
def implications(items):
    # P: input bit has value p. Q: output bit has value q. Challenge
    # not-Q => not-P only for nonvacuous, nonconstant observed implications.
    result = []
    for a in BITS:
        for p in (0, a):
            matches = [y for x, y in items if x & a == p]
            if len(matches) < 2 or len(matches) == len(items):
                continue
            for b in BITS:
                q = matches[0] & b
                if all(y & b == q for y in matches) and any(y & b != q for _, y in items):
                    result.append((a, p, b, q))
    return result


def proposals(samples, events, rng):
    values, ambiguous, scores, _ = snapshot(samples)
    unseen = [x for x in range(N) if x not in samples]
    anchor = events[-1]['x']
    baseline = cover_input(samples, rng)
    rules = implications(tuple(sorted(samples.items())))
    ranks, obs, history = {}, {}, {}
    misses = [e for e in events if e['miss']]
    for x in unseen:
        y = values[x]
        near = [i for i in samples if (i ^ x) in BITS]
        # For a known intervention T_b and unknown F, compare F(T_b(i))
        # against T_b(F(i)). Only the former needs a new environment call.
        noncommute = sum(y != (samples[i] ^ (i ^ x)) for i in near)
        violations = sum(x & a == p and y & b != q for a, p, b, q in rules)
        gain = uncovered_pairs(x, samples)
        ranks[x] = (int(x == baseline), int((anchor ^ x) in BITS), scores[x],
                    noncommute, violations, int((7 ^ x) in samples),
                    sum(y == v for v in samples.values()), (1 + scores[x]) if x not in ambiguous else 0.)
        obs[x] = [len(samples)/8, gain/3, scores[x], int(x in ambiguous), len(near)/3,
                  int(y != x), len(set(i ^ v for i, v in samples.items()))/2,
                  min((x ^ i).bit_count() for i in samples)/3]
        history[x] = [int(events[-1]['miss']), len(misses)/len(events),
                      (x ^ misses[-1]['x']).bit_count()/3 if misses else 0.,
                      sum(x in e['revised'] for e in misses)/5, int(x in events[-1]['revised'])]
    choices, evidence, memory = [], [], []
    for j, method in enumerate(METHODS):
        allowed = [x for x in unseen if ranks[x][j] > 0]
        if not allowed:
            choices.append(-1)
            evidence.extend([0.] * 8)
            memory.extend([0.] * 8)
            continue
        # Use deterministic tie breaks without consuming the baseline's RNG.
        x = max(allowed, key=lambda z: (ranks[z][j], obs[z][1], -z))
        choices.append(x)
        evidence.extend(obs[x])
        prior = [e for e in events if e['method'] == method]
        # Re-score a past method's forecast against facts learned SINCE it ran.
        errors = [e['after'][later['x']] != later['actual'] for e in prior
                  for later in events[e['step']:]]
        memory.extend(history[x] + [len(prior)/5, sum(e['miss'] for e in prior)/5,
                                    sum(errors)/max(1, len(errors))])
    return choices, evidence, memory


def select(mode, proposals_, scores, rng):
    choices, evidence, _ = proposals_
    eligible = [j for j, x in enumerate(choices) if j and x >= 0 and x != choices[0]
                and (mode == 'free' or evidence[8*j+1] >= evidence[1])]
    if mode == 'cover' or not eligible:
        return 0
    if mode == 'random_safe':
        return rng.choice([0] + eligible)
    if mode not in ('free', 'safe', 'no_memory'):
        raise ValueError(mode)
    j = max(eligible, key=lambda i: scores[i])
    return j if scores[j] - scores[0] >= MARGIN else 0


def training_examples(train, seed, per_family=512):
    # Teacher labels use source worlds only. Counterfactual credit is the net
    # number of correct entries after each probe relative to the cover probe.
    rng = Random(seed)
    for group in train.values():
        for _ in range(per_family):
            truth = table(rng.choice(group), rng.choice(BITS))
            samples, events = {}, []
            record(samples, events, rng.randrange(N), 'initial', truth.__getitem__)
            for _ in range(5):
                choices, obs, hist = proposals(samples, events, rng)
                outcomes = {}
                for x in set(choices) - {-1}:
                    after = snapshot({**samples, x: truth[x]})[0]
                    outcomes[x] = sum(a == b for a, b in zip(after, truth))
                gains = [outcomes[x] - outcomes[choices[0]] if x >= 0 else 0 for x in choices]
                yield obs, hist, gains, [x >= 0 for x in choices]
                j = 0 if rng.random() < .4 else rng.choice([i for i, x in enumerate(choices) if x >= 0])
                record(samples, events, choices[j], METHODS[j], truth.__getitem__)

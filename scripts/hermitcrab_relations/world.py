"""Finite lab: independent execution oracle and unlabeled experiment generator.

Only the oracle knows transition semantics. The learner gets opaque action IDs,
text embeddings, a start state and exactly one observed endpoint per query.
"""
from itertools import combinations
from random import Random

N = 8
COLORS = '红绿蓝'
ACTIONS = tuple(f'{verb}{c}灯' for verb in ('打开', '关闭', '切换') for c in COLORS) + tuple(
    f'若{c}灯亮则切换{COLORS[(i + 1) % 3]}灯' for i, c in enumerate(COLORS))


def execute(program, start):
    if not 0 <= start < N:
        raise ValueError('invalid state')
    for op in program:
        if not 0 <= op < len(ACTIONS):
            raise ValueError('invalid operation')
        kind, i = divmod(op, 3)
        flag = 1 << i
        if kind == 0:
            start |= flag
        elif kind == 1:
            start &= ~flag
        elif kind == 2:
            start ^= flag
        elif start & flag:
            start ^= 1 << ((i + 1) % 3)
    return start


def variants(root):
    """One family: original, all nonempty deletions and adjacent swaps."""
    for size in range(len(root), 0, -1):
        for sub in combinations(root, size):
            yield sub
    for i in range(len(root) - 1):
        yield root[:i] + (root[i+1], root[i]) + root[i+2:]


def programs(seed, lengths, count):
    rng = Random(seed)
    result = set()
    while len(result) < count:
        result.add(tuple(rng.sample(range(len(ACTIONS)), rng.choice(lengths))))
    return sorted(result)


def pool(roots, expanded):
    seqs = {p for root in roots for p in (variants(root) if expanded else [root])}
    return [(p, x) for p in sorted(seqs) for x in range(N)]


def signature(program):
    return tuple(execute(program, x) for x in range(N))


def alternate(program):
    mid = len(program) // 2
    return program[:mid] + (program[mid+1], program[mid]) + program[mid+2:]


def holds(mapping, premise, conclusion):
    """Strict rule on sets of states, never the converse or a physical inverse."""
    return all(y in conclusion for x, y in enumerate(mapping) if x in premise)

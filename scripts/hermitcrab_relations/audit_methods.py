"""Independent ledger audit: reconstruct decisions and score chains by table lookup."""
from argparse import ArgumentParser
from collections import Counter
import gzip
import json
from pathlib import Path
from random import Random
from statistics import mean

from backbone import digest
from hrem import replay
from method_memory import METHODS, partition, proposals, select, world_for
from r5 import paths_for_test


def require(ok, message):
    if not ok:
        raise ValueError(message)


def rollout(tables, paths):
    values = []
    for path in paths:
        current = tuple(range(8))
        for op in path:
            current = tuple(map(tables[op].__getitem__, current))
        values.append(current)
    return values


def check_trials(data, row, world, prefixes, paths, expected):
    repair, methods = [], Counter()
    logs = data['logs']
    require(len(logs) == len(data['decisions']) == 12, 'action count')
    for op, events in enumerate(logs):
        observations = replay(events)
        require(len(observations) == 6, 'invalid budget')
        require(all(world[op][x] == y for x, y in observations.items()), 'incorrect outcome')
        seed = data['seed'] * 100 + op
        rng, tie = Random(seed), Random(seed + 1000000)
        prefix = prefixes[op] or (rng.randrange(8),)
        require(tuple(observations)[:len(prefix)] == prefix, 'common initial probes')
        steps = data['decisions'][op]
        require(len(steps) == 6 - len(prefix), 'decision count')
        for i, d in enumerate(steps, len(prefix)):
            past = events[:i]
            state = {e['x']: e['actual'] for e in past}
            options = proposals(state, past, rng)
            selector = 'free' if data['mode'] == 'free_no_memory' else data['mode']
            j = select(selector, options, d['scores'], tie)
            require(j == d['selected'] and d['choices'] == options[0], 'selected method')
            require(events[i]['x'] == options[0][j] and events[i]['method'] == METHODS[j], 'query')
            if selector != 'free':
                def gain(x):
                    return sum(not any((x & m) == (v & m) for v in state) for m in (3, 5, 6))
                require(gain(events[i]['x']) == max(map(gain, set(range(8)) - set(state))), 'pair guard')
            methods[METHODS[j]] += 1
        if prefixes[op]:
            require(events[1]['miss'], 'counterexample')
            success = [tuple(e['after']) == world[op] for e in events[1:]]
            repair.append(next((i for i in range(5) if all(success[i:])), 5))
    require(methods == row['methods'], 'method counts')
    if repair:
        target = row['metrics']['repair']
        require(mean(repair) == target['capped_steps'], 'recovery time')
        require(mean(t <= 2 for t in repair) == target['stable_two'], 'early recovery')
        require(mean(t == 5 for t in repair) == target['unresolved'], 'late recovery')
    for k in (3, 4, 5, 6):
        tables = [e[k-1]['after'] for e in logs]
        actual = rollout(tables, paths)
        exact = [a == b for a, b in zip(actual, expected)]
        score = row['metrics'][str(k)]
        require(mean(a and b for a, b in zip(exact[::2], exact[1::2])) == score['both'], 'both')
        hits = [x == y for a, b in zip(actual[::2], expected[::2]) for x, y in zip(a, b)]
        require(mean(hits) == score['endpoint'], 'long chain')
        require(mean(tuple(a) == b for a, b in zip(tables, world)) == score['exact'], 'exact')
        errors = sum(x != y for a, b in zip(tables, world) for x, y in zip(a, b))
        require(1 - errors / (12 * (8-k)) == score['unseen'], 'unseen')
        repeat = sum(e[j]['miss'] and e[j-1]['miss'] for e in logs for j in range(1, k))
        require(repeat / 12 == score['consecutive'], 'consecutive')


def audit(folder):
    report = json.loads((folder / 'r5.json').read_text(encoding='utf8'))
    for stem, suffix in [('ledger', '.jsonl.gz'), ('runs', '.json.gz')]:
        require(digest(folder / (stem + suffix)) == report[stem], 'hash ' + stem)
    with gzip.open(folder / 'runs.json.gz', 'rt', encoding='utf8') as f:
        rows = json.load(f)
    keys = ('split', 'domain', 'seed', 'mode', 'init')
    paths, cache, seen = paths_for_test(), {}, set()
    require(len(set(paths)) == 256, 'chain count')
    with gzip.open(folder / 'ledger.jsonl.gz', 'rt', encoding='utf8') as f:
        for row, line in zip(rows, f, strict=True):
            data = json.loads(line)
            key = tuple(row[k] for k in keys)
            require(key not in seen and key == tuple(data[k] for k in keys), 'key')
            seen.add(key)
            if key[:3] not in cache:
                world, prefixes = world_for(partition(key[0])[1], key[2], key[1] == 'correction')
                cache[key[:3]] = world, prefixes, rollout(world, paths)
            world, prefixes, expected = cache[key[:3]]
            check_trials(data, row, world, prefixes, paths, expected)
    require(len(seen) == report['trials'], 'trial count')
    print('verified', len(seen), 'trials', len(seen)*72, 'observations', len(seen)*4, 'snapshots')


if __name__ == '__main__':
    parser = ArgumentParser()
    parser.add_argument('folder', type=Path)
    audit(parser.parse_args().folder)

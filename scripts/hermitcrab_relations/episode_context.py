"""R6: source-only episode replay, entity-free descriptions and method credit."""
from random import Random

from curiosity import BITS
from hrem import record, snapshot
from hrem_tasks import table
from method_memory import METHODS, partition, proposals

LABELS = dict(zip(METHODS, ('覆盖', '单变', '分歧', '交换', '逆否', '对称', '同果', '反例')))
K = 16


def describe(events):
    """Only visible prefix information; no task id, teacher, future or label."""
    if not 1 <= len(events) <= 5:
        raise ValueError('expected one to five observations')
    parts = []
    for i, e in enumerate(events):
        distance = (e['x'] ^ events[i-1]['x']).bit_count() if i else 0
        effect = '翻转' if e['actual'] != e['x'] else '不变'
        outcome = '初' if not i else ('错' if e['miss'] else '对')
        parts.append(f"{LABELS.get(e['method'], '观察')}变{distance}位{effect}预测{outcome}改{len(e['revised'])}")
    return '，'.join(parts)


def source_episodes(split, per_family=512):
    """Replay R5's source sampling order. Keep outcome credit separate from keys."""
    train, _ = partition(split)
    rng = Random(split + 270)
    for group in train.values():
        for _ in range(per_family):
            condition = rng.choice(group)
            truth = table(condition, rng.choice(BITS))
            samples, events = {}, []
            record(samples, events, rng.randrange(8), 'initial', truth.__getitem__)
            for step in range(1, 6):
                choices, obs, hist = proposals(samples, events, rng)
                desc = describe(events)
                outcomes = {}
                for x in set(choices) - {-1}:
                    after = snapshot({**samples, x: truth[x]})[0]
                    outcomes[x] = sum(a == b for a, b in zip(after, truth))
                gains = [outcomes[x] - outcomes[choices[0]] if x >= 0 else None for x in choices]
                yield dict(step=step, condition=condition, text=desc, vector=obs+hist, gains=gains)
                available = [j for j, x in enumerate(choices) if x >= 0]
                j = 0 if rng.random() < .4 else rng.choice(available)
                record(samples, events, choices[j], METHODS[j], truth.__getitem__)


def diversify(order, records, k=K):
    # Only one vote per rule/complement pair, not one vote per replay.
    seen, picks = set(), []
    for i in order:
        f = records[i]['condition']
        group = min(f, f ^ 255)
        if group in seen:
            continue
        seen.add(group)
        picks.append(i)
        if len(picks) == k:
            break
    return picks


def combine(baseline, neighbors):
    """Regress toward R5 when a method had little or no support in memory."""
    scores = list(baseline)
    for j in range(1, len(METHODS)):
        votes = [r['gains'][j] for r in neighbors if r['gains'][j] is not None]
        if votes:
            # 16 pseudo-observations: historical weight never exceeds 1/2.
            scores[j] = (K * baseline[j] + sum(votes)) / (K + len(votes))
    return scores

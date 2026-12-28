"""R7-A/C controlled Chinese relation families, with executable semantics.

The three local roles 甲/乙/丙 denote bit 0/1/2. Each sentence describes
one action. Device name and site are nuisance variables, not additional bits.
"""
from itertools import product
from random import Random

ROLES = '甲乙丙'
VERBS = ('打开', '关闭', '切换')
LABELS = ('equivalent', 'swap', 'polarity', 'drop_condition', 'missing_target', 'verb')
TEMPLATES = (
    '若{p}，就{a}。', '如果{p}，那么{a}。', '{p}时，{a}。',
    '当{p}时，执行操作：{a}。', '只要{p}，就{a}。', '操作条件为{p}，操作为{a}。',
    '如果{p}，执行以下操作：{a}。', '在{p}的情况下，{a}。',
    '执行{a}的条件是{p}。', '检查条件：{p}。条件成立则{a}。',
)
BASE = list(product('东南西北', '山海河湖林', ('灯', '门', '窗', '阀', '风扇', '水泵', '电路', '开关')))
NOVEL = list(product('东西南北', '桥港园', ('空调', '电脑', '通道')))
RULES = [(i, p, j, v) for i, p, j, v in product(range(3), range(2), range(3), range(3)) if i != j]
ALL = RULES + [(-1, -1, j, v) for j in range(3) for v in range(3)] + [
    (i, p, -1, v) for i in range(3) for p in range(2) for v in range(3)]


def run(rule, state):
    i, p, j, v = rule
    if j < 0:
        return -1  # Underspecified instruction; never a negative answer.
    if i >= 0 and (state >> i) & 1 != p:
        return state
    bit = 1 << j
    return (state | bit, state & ~bit, state ^ bit)[v]


def render(rule, entity, t):
    i, p, j, v = rule
    region, site, kind = entity
    prefix = region + site + '站：'
    target = ROLES[j] + kind if j >= 0 else ('未指定的' if t < 8 else '某个') + kind
    action = VERBS[v] + target
    if i < 0:
        return prefix + ('无条件' if t < 8 else '直接') + action + '。'
    predicate = ROLES[i] + kind + ('已开启' if p else '已关闭')
    return prefix + TEMPLATES[t].format(p=predicate, a=action)


def change(r, label, rng):
    i, p, j, v = r
    return (r, (j, p, i, v), (i, 1-p, j, v), (-1, -1, j, v),
            (i, p, -1, v), (i, p, j, (v + rng.choice((1, 2))) % 3))[label]


def build(seed=73101, size=100000, test_size=2400):
    """Pairs share a rule family. No sentence string crosses train/eval.

    Wording-only checks reuse train devices but hold out templates; entity-only
    checks do the reverse. Cross has both axes unseen. Cross-entity negatives
    are equally likely to differ by order, polarity, or action.
    """
    rng = Random(seed)
    texts, index, rules = [], {}, []
    seen, groups = set(), {}

    def register(rule, e, t):
        text = render(rule, e, t)
        if text not in index:
            index[text] = len(texts)
            texts.append(text)
            rules.append(rule)
        idx = index[text]
        if rules[idx] != rule:
            raise RuntimeError('ambiguous rendering')
        return idx

    for split, entities, styles in [('train', BASE, range(8)), ('entity', NOVEL, range(8)),
                                    ('wording', BASE, range(8, 10)), ('cross', NOVEL, range(8, 10))]:
        n = size if split == 'train' else test_size
        for arm in ('A', 'C'):
            rows = []
            for k in range(n):
                label = k % 5 if arm == 'A' else (0 if k % 2 == 0 else (1, 2, 5)[(k//2) % 3])
                for _ in range(500):
                    left = rng.choice(RULES)
                    e, t = rng.choice(entities), rng.choice(styles)
                    other = e if arm == 'A' else rng.choice(entities)
                    # Change the surface template for every class, not only positives.
                    u = rng.choice(styles)
                    if (arm == 'C' and other[2] == e[2]) or u == t:
                        continue
                    a = register(left, e, t)
                    b = register(change(left, label, rng), other, u)
                    pair = min(a, b), max(a, b)
                    if pair not in seen:
                        seen.add(pair)
                        rows.append((a, b, label) if rng.random() < .5 else (b, a, label))
                        break
                else:
                    raise RuntimeError(f'exhausted {split}/{arm}/{label}')
            groups[split + '/' + arm] = rows
    train_ids = {i for arm in ('A', 'C') for a, b, _ in groups['train/'+arm] for i in (a, b)}
    if any(i in train_ids for k, rows in groups.items() if not k.startswith('train/')
           for a, b, _ in rows for i in (a, b)):
        raise ValueError('train/evaluation sentence overlap')
    return texts, rules, groups

"""Text-only component extraction for the controlled R7 Chinese grammar."""
from itertools import product
from random import Random
import re

from r7_tasks import RULES, change

# Lexical cues only. Never pass a generator rule, template id or pair label.
ROLE = re.compile('[甲乙丙]')
CONDITION = re.compile('已开启|已关闭')
ACTION = re.compile('(?<!已)(?:打开|关闭|切换)')


def spans(text):
    actions = list(ACTION.finditer(text))
    states = list(CONDITION.finditer(text))
    names = list(ROLE.finditer(text))
    if len(actions) != 1 or len(states) > 1 or len(names) > 2:
        raise ValueError('outside the controlled grammar: ' + text)
    trigger = polarity = None
    if states:
        polarity = states[0]
        # Nearest role to the left of the state adjective is the condition.
        before = [n for n in names if n.end() <= polarity.start()]
        if not before:
            raise ValueError('condition without a subject')
        trigger = before[-1]
        names.remove(trigger)
    if len(names) > 1:
        raise ValueError('ambiguous role')
    parts = [trigger, polarity, actions[0], names[0] if names else None]
    return [m.span() if m else None for m in parts]


def variants(text):
    bounds = spans(text)
    # Keep the rest of the sentence verbatim. Absent slots mean zero delta.
    removed = [text[:b[0]] + text[b[1]:] if b else None for b in bounds]
    pieces = [text[b[0]:b[1]] if b else None for b in bounds]
    order = sorted(range(4), key=lambda i: bounds[i][0] if bounds[i] else len(text))
    return removed, pieces, order


def fresh(seed=78431, n=2400):
    """New sites, device nouns, and object-before-verb wording. Test only."""
    entities = list(product('东南西北', '林山海', ('电灯', '水阀', '风机')))
    rng = Random(seed)
    texts, rules, ids, groups, seen = [], [], {}, {}, set()

    def register(r, e, t):
        i, p, j, v = r
        name = '甲乙丙'
        condition = name[i] + e[2] + ('已开启' if p else '已关闭') if i >= 0 else '无条件'
        target = (name[j] if j >= 0 else '未知的') + e[2]
        verb = ('打开', '关闭', '切换')[v]
        action = '把' + target + verb
        formats = ('当{}时，{}。', '{}，前提是{}。', '如果{}，就{}。', '{}，条件为{}。')
        args = (action, condition) if t % 2 else (condition, action)
        text = e[0]+e[1]+'区：' + formats[t].format(*args)
        if text not in ids:
            ids[text] = len(texts)
            texts.append(text)
            rules.append(r)
        return ids[text]

    for arm in ('A', 'C'):
        rows = []
        for k in range(n):
            label = k % 5 if arm == 'A' else (0 if k % 2 == 0 else (1, 2, 5)[k//2 % 3])
            for _ in range(500):
                a = rng.choice(RULES)
                e = rng.choice(entities)
                f = e if arm == 'A' else rng.choice(entities)
                if arm == 'C' and e[2] == f[2]:
                    continue
                t, u = rng.sample(range(4), 2)
                x, y = register(a, e, t), register(change(a, label, rng), f, u)
                pair = tuple(sorted((x, y)))
                if pair not in seen:
                    seen.add(pair)
                    rows.append((x, y, label) if rng.random() < .5 else (y, x, label))
                    break
            else:
                raise RuntimeError('fresh split exhausted')
        groups['fresh/'+arm] = rows
    return texts, rules, groups

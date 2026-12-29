"""Unordered lexical candidates. Only raw text enters extract()."""
from random import Random
import re

# Lexical inventory shared by every arm. No role annotation, syntactic
# direction, template index or generator metadata. Longest match first.
LEX = re.compile('已关闭|已开启|打开|切换|关闭|甲|乙|丙')
BREAK = re.compile('[，。：；]')
WIDTH = 6


def extract(text):
    hits = list(LEX.finditer(text))
    if not hits or len(hits) > WIDTH:
        raise ValueError('outside controlled vocabulary or candidate budget')
    parts = []
    for h in hits:
        start, stop = h.span()
        clause = len(BREAK.findall(text, 0, start))
        parts.append((h.group(), text[:start]+text[stop:], clause))
    return parts


def holdout(seed=81219):
    # Fresh pairs on unseen surface order. Each stress variant represents
    # exactly the same sampled operations. Repeating P in P and P is idempotent.
    from r7b_spans import fresh
    _, rules, pairs = fresh(seed=seed)
    rng = Random(seed+7)
    devices = ['风扇','电灯','通道','水泵']
    texts, labels, groups = [], [], {}
    # A repeated unconditional statement has no predicate to repeat.
    # Share that test-only text ID across the two matched stress sets.
    index = {}
    for kind in ('reverse','fused','repeat'):
        seen = set()
        def add(r, device, site, post):
            i,p,j,v = r
            name = '甲乙丙'
            pred = name[i]+device+('已开启' if p else '已关闭') if i >= 0 else '无条件'
            target = (name[j] if j >= 0 else '某个')+device
            verb = ('打开','关闭','切换')[v]
            action = '将'+target+verb if post else verb+target
            if kind == 'repeat' and i >= 0:
                pred = pred+'并且'+pred
            sep = '' if kind == 'fused' else '，'
            text = site+'室：'+action+sep+'条件为'+pred+'。'
            if text not in index:
                index[text] = len(texts)
                texts.append(text)
                labels.append(r)
            if labels[index[text]] != r:
                raise ValueError('conflicting rule for the same text')
            return index[text]
        rng = Random(seed+7)
        for arm in ('A','C'):
            rows = []
            for a,b,y in pairs['fresh/'+arm]:
                u,v = rng.sample(devices,2)
                site = rng.choice('东西南北')+rng.choice('山海河湖林')
                post = bool(rng.randrange(2))
                x = add(rules[a],u,site,post)
                z = add(rules[b],u if arm == 'A' else v,site,not post)
                key = tuple(sorted((x,z)))
                if key not in seen:
                    rows.append((x,z,y))
                    seen.add(key)
            groups[kind+'/'+arm] = rows
    return texts, labels, groups

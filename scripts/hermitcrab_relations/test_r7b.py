import unittest

from r7_tasks import ALL, BASE, TEMPLATES, render, run
from r7b_spans import variants, fresh


class ComponentTest(unittest.TestCase):
    def test_both_orders_and_missing(self):
        for rule in ALL:
            i,p,j,v = rule
            for t in range(len(TEMPLATES)):
                text = render(rule, BASE[0], t)
                cuts, chunks, order = variants(text)
                self.assertEqual(chunks, ['甲乙丙'[i] if i >= 0 else None,
                                         ('已关闭','已开启')[p] if i >= 0 else None,
                                         ('打开','关闭','切换')[v], '甲乙丙'[j] if j >= 0 else None])
                self.assertEqual(sorted(order), list(range(4)))
                for cut, chunk in zip(cuts, chunks):
                    if chunk:
                        self.assertEqual(len(cut), len(text)-len(chunk))
                    else:
                        self.assertIsNone(cut)

    def test_same_verb_twice(self):
        text = '执行关闭乙灯的条件是甲灯已关闭。'
        cuts, _, order = variants(text)
        self.assertEqual(cuts[2], '执行乙灯的条件是甲灯已关闭。')
        self.assertEqual(cuts[1], '执行关闭乙灯的条件是甲灯。')
        self.assertEqual(order, [2,3,0,1])

    def test_ambiguous(self):
        with self.assertRaises(ValueError):
            variants('打开甲灯，关闭乙灯。')

    def test_fresh_reversible(self):
        texts, rules, groups = fresh()
        self.assertEqual((texts,rules,groups), fresh())
        self.assertTrue(all('区：' in t and '把' in t for t in texts))
        for t, (i,p,j,v) in zip(texts,rules):
            _, parts, _ = variants(t)
            self.assertEqual(parts[-1], '甲乙丙'[j] if j >= 0 else None)
        for rows in groups.values():
            self.assertEqual(len(rows), 2400)
            for a,b,label in rows:
                same = all(run(rules[a], x) == run(rules[b], x) for x in range(8))
                self.assertEqual(same, label == 0)

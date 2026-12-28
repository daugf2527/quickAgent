import unittest

from r7d_candidates import extract, holdout, WIDTH
from r7_tasks import run


class TestUnordered(unittest.TestCase):
    def test_no_role_sort(self):
        text = '关闭乙灯，条件为甲灯已关闭。'
        parts = extract(text)
        self.assertEqual([x[0] for x in parts], ['关闭','乙','甲','已关闭'])
        self.assertEqual(parts[0][1], '乙灯，条件为甲灯已关闭。')
        self.assertEqual(parts[0][2],parts[1][2])
        self.assertNotEqual(parts[0][2],parts[2][2])
        self.assertEqual(len(set(x[2] for x in extract(text.replace('，','')))),1)

    def test_repeated_and_missing(self):
        self.assertEqual(len(extract('甲灯已关闭并且甲灯已关闭，切换乙灯。')), WIDTH)
        self.assertEqual(len(extract('打开某个灯，条件为甲灯已关闭。')),3)
        with self.assertRaises(ValueError):
            extract('甲乙丙甲乙丙甲')

    def test_controlled_effects(self):
        texts,rules,groups = holdout()
        self.assertEqual(len(texts),len(set(texts)))
        for arm in ('A','C'):
            reference = None
            for kind in ('reverse','fused','repeat'):
                items = [(rules[a],rules[b],y) for a,b,y in groups[kind+'/'+arm]]
                if reference is None:
                    reference = items
                self.assertEqual(items,reference)
                for a,b,y in items:
                    self.assertEqual(all(run(a,s)==run(b,s) for s in range(8)), y==0)

    def test_vocabulary_never_returns_role_ids(self):
        self.assertEqual(extract('甲灯，甲灯'),[('甲','灯，甲灯',0),('甲','甲灯，灯',1)])

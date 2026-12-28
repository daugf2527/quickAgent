"""R12: exact small cases, paired budgets and blind transfer, without a GPU."""
from itertools import combinations
from pathlib import Path
import unittest

from r8_expr import poly
from r11_teacher import library
from r12_graph import (SUPPORT,QUERY,available,closure,compile_one,discover,
                       generate,instantiate,planner,supervised)


class CurriculumTests(unittest.TestCase):
    def test_direct_not_transitive(self):
        recipes=((1,()),('+',(0,)),('-',(0,)),('*',(1,2)))
        graph=discover(recipes)
        self.assertEqual(graph,(0,1,1,6))
        self.assertEqual(closure(graph),(1,3,5,15))
        self.assertEqual(available(graph,3),[2])
        self.assertIsNone(compile_one(recipes[3],{0:True,1:True}))

    def test_zero_now_but_not_at_horizon(self):
        graph=(0,1,1,6,0)
        gain=(0,0,0,20,4)
        best=planner(graph,gain)
        self.assertEqual(best(0,3),4)
        self.assertEqual(best(0,4),20)
        self.assertEqual(best(16,3),0)
        self.assertEqual(best(1,3),20)

    def test_shift_has_no_effect_on_labels(self):
        for i in range(10):
            a,b=(generate(k,i) for k in ('diamond','shift'))
            self.assertEqual((a.graph,a.recipes,a.old),(b.graph,b.recipes,b.old))
            self.assertNotEqual(a.new,b.new)
            self.assertEqual(list(supervised(a)),list(supervised(b)))
            self.assertEqual(sum(a.old),SUPPORT)
            self.assertEqual(sum(b.new),QUERY)

    def test_budget_bound(self):
        for name in ('diamond','long'):
            for i in range(20):
                e=generate(name,i)
                required=closure(e.graph)[e.focus]
                self.assertTrue(required & (1<<e.base))
                self.assertEqual(required.bit_count(),e.budget)
                self.assertEqual(e.old[e.base]+e.new[e.base],0)

    def test_planner_matches_all_closed_sets(self):
        for i in range(20):
            e=generate('mixed',i)
            def closed(ids):
                mask=sum(1<<i for i in ids)
                return all(not e.graph[j] & ~mask for j in ids)
            legal=[sum(e.old[j] for j in ids) for ids in combinations(range(10),e.budget) if closed(ids)]
            self.assertEqual(planner(e.graph,e.old)(0,e.budget),max(legal))

    def test_compiled_macro_keeps_order(self):
        cache=Path(__file__).resolve().parents[2]/'docs/hermitcrab-relations/r11/teacher.json'
        rules=library(cache)
        for name in ('mixed','diamond','long'):
            e=generate(name,3)
            reg={}
            for _ in e.recipes:
                i=available(e.graph,sum(1<<j for j in reg))[0]
                reg[i]=compile_one(e.recipes[i],reg)
                a,b=instantiate(reg[i],rules,'fresh')
                self.assertNotEqual(a,b)
                self.assertEqual(poly(a),poly(b))

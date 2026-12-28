"""Portable tests: grammar safety, ordered equivalence, no budget or split drift."""
import gzip
import json
from pathlib import Path
import unittest

from r8_expr import poly
from r11_teacher import library, match, parse, rewrite, validate


class TeacherTests(unittest.TestCase):
    def test_bad_grammar(self):
        for s in ('A/B','AB','eval(A)','A**B','-A','A\nB','A+B#x','A' * 49):
            with self.assertRaises(ValueError):
                parse(s)

    def test_order_matters(self):
        for s in ('B*A+C*A','A*B+C*A','A*(B+C)'):
            with self.assertRaises(ValueError):
                validate(1,s)

    def test_compound_bindings(self):
        rule = validate(2,'A*C+B*C')
        term = parse('(A*B+C)*(A-B)')
        self.assertIsNotNone(match(term,rule[0]))
        alt = rewrite(term,rule)
        self.assertNotEqual(term,alt)
        self.assertEqual(poly(term),poly(alt))
        self.assertEqual(rewrite('Z',rule),'Z')
        self.assertIsNone(rewrite(None,rule))


class RolloutTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(__file__).resolve().parents[2]/'docs/hermitcrab-relations/r11'
        cls.rules = library(root/'teacher.json')
        cls.report = json.loads((root/'report.json').read_text())['scores']
        with gzip.open(root/'ledger.jsonl.gz','rt',encoding='utf8') as f:
            cls.rows = [json.loads(x) for x in f]

    def test_same_frontier(self):
        self.assertEqual(len(self.rules),4)
        for g in self.rows:
            self.assertEqual(len(g['rows']),24)
            for r in g['rows']:
                for mode,ids in r['tries'].items():
                    self.assertEqual(len(ids),4)
                    self.assertEqual(len(set(ids)),4)
                    if mode!='raw':
                        self.assertEqual(r['first'],ids[:2])

    def test_transfer(self):
        for name,data in self.report.items():
            split,part = name.split('/')
            groups = [g for g in self.rows if g['split']==split]
            self.assertEqual(len({g['idx'] for g in groups}),data['counts']['batches'])
            for policy,counts in data['wins'].items():
                success = 0
                for g in groups:
                    rule = str(g['choice'].get(policy,policy))
                    tasks = g['rows'][:12] if part=='old' else g['rows'][12:]
                    success += sum(r['answer'] in r['tries'][rule] for r in tasks)
                self.assertEqual(success,counts['success'])
                if policy!='raw':
                    self.assertEqual(success,data['wins']['same']['success']+counts['extra']-counts['lost'])

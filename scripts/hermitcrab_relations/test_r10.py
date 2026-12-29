"""Portable tests of R10's saved intervention logs (no CUDA required)."""
import gzip
import json
from collections import Counter
from pathlib import Path
import unittest


class Recovery(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        path = Path(__file__).resolve().parents[2]/'docs/hermitcrab-relations/r10'
        cls.scores = json.loads((path/'report.json').read_text())['scores']
        with gzip.open(path/'ledger.jsonl.gz','rt',encoding='utf8') as f:
            cls.rows = [json.loads(x) for x in f]
        cls.pending = [r for r in cls.rows if r['arms']]
        cls.fit = json.loads((path/'fit.json').read_text())

    def test_matched(self):
        keys = [(r['uid'],r['seed']) for r in self.rows]
        self.assertEqual(len(keys),len(set(keys)))
        self.assertEqual(len(keys),sum(x['n'] for x in self.scores.values()))
        index = dict(zip(keys,self.rows))
        for r in self.rows:
            peer = r['uid'].split('/')[0]+('/plain' if r['view']=='hidden' else '/hidden')
            self.assertEqual(r['gap'],index[peer,r['seed']]['gap'])

    def test_no_recheck(self):
        for r in self.pending:
            for arm in r['arms'].values():
                ids = list(r['initial'])
                for step in arm['trace']:
                    self.assertLessEqual(len(step['checked']),self.fit['quota'])
                    ids.extend(step['checked'])
                self.assertEqual(len(set(ids)),len(ids))
                self.assertEqual(len(ids)-len(r['initial']),arm['spent'])
                self.assertLessEqual(arm['spent'],self.fit['cap'])

    def test_no_premature_solution(self):
        for r in self.pending:
            for v in r['arms'].values():
                if v['at']<0:
                    continue
                self.assertGreaterEqual(v['at'],{'two':3,'one':2,'open':0}[r['gap']])
                self.assertEqual(v['trace'][-1]['tick'],v['at'])
                self.assertTrue(v['trace'][-1]['checked'])

    def test_guard_only_after_updates(self):
        for r in self.pending:
            p,g = (r['arms'][k] for k in ('preview','guard'))
            self.assertEqual(p['route'],g['route'])
            self.assertEqual(p['trace'],[s for s in g['trace'] if s['tick']!=6])
            if p['at']>=0:
                self.assertEqual(p,g)

    def test_saved_counts(self):
        for group,score in self.scores.items():
            rows = [r for r in self.pending if r['uid'].split('-')[0]+'/'+r['view']==group]
            self.assertEqual(len(rows),score['pending'])
            for arm,metrics in score['arms'].items():
                entries = [r['arms'][arm] for r in rows]
                self.assertEqual(sum(v['at']>=0 for v in entries),metrics['solved'])
                self.assertEqual(sum(v['spent'] for v in entries),metrics['cost'])
                for key,value in Counter(v['route'] for v in entries).items():
                    self.assertEqual(metrics[key],value)

"""Pure Python tests for R15; no accelerator or torch required."""
import unittest
from dataclasses import replace
from r15_lab import (ALL, LIMIT, SCENARIOS, TABLE, Model, examples, features,
                     lab, returns, signals, update)


class TestCuriosity(unittest.TestCase):
    def test_distinct_hypotheses(self):
        self.assertEqual(len(set(TABLE)),18)
        for row in TABLE:
            self.assertTrue(set(row)=={0,1})

    def test_no_external_task(self):
        for split in SCENARIOS:
            w=lab(split,41)
            self.assertTrue(all(v is None for v in w.topics[:12]))
            if split=='silent':
                self.assertEqual(set(w.topics),{None})
                for k,p in zip(w.kits,w.probes):
                    self.assertEqual(returns(Model(),k,p[:4],w.topics[:4])[0],0)

    def test_confirm_revoke(self):
        m=Model(3,(0,))
        for x in (7,12):
            self.assertFalse(m.verified())
            m=m.probe((x,TABLE[0][x]))
        self.assertTrue(m.verified())
        self.assertEqual(m.discovery,1)
        m=m.probe((9,1-TABLE[0][9]))
        self.assertFalse(m.verified())
        self.assertEqual(m.discovery,-1)
        self.assertEqual(m.live,())
        self.assertFalse(m.probe((1,0)).verified())

    def test_partition_and_perfect_controller(self):
        for split in ('train',*SCENARIOS):
            w=lab(split,1)
            for j,obs in enumerate(w.probes):
                seen={x for x,y in obs}
                self.assertEqual(len(seen),LIMIT)
                self.assertFalse(seen.intersection(w.unseen[j]))
                self.assertEqual(seen.union(w.unseen[j]),set(range(16)))
                r=w.laws[j]
                if r is not None:
                    m=Model()
                    for o in obs:
                        m=m.probe(o)
                        self.assertIn(r,m.live)

    def test_prefix_and_observation(self):
        for i in range(6):
            labs=[lab(k,i) for k in ('rapid','stable','silent','burst','drift')]
            self.assertEqual(len({w.probes for w in labs}),1)
            self.assertEqual(len({w.kits for w in labs}),1)
            self.assertEqual(labs[0].topics[:21],labs[3].topics[:21])
            self.assertNotEqual(labs[0].topics,labs[3].topics)
            self.assertNotEqual(lab('train',i).probes,labs[0].probes)

    def test_progress_is_signed(self):
        m=Model(1,ALL,0,.1)
        first=m.probe((0,1))
        self.assertLess(first.progress,0)
        self.assertEqual(first.rewards()[2],first.progress)
        self.assertEqual(Model().probe((1,0)).progress,0.)

    def test_bounded_causal_state(self):
        d=(.8,)*8
        m=Model().probe((0,0))
        state=update((0.,)*8,signals(m,False),d)
        self.assertEqual(len(features(m,0,(None,),state)),19)
        self.assertEqual(features(m,0,(None,),state)[-8:],state)
        self.assertEqual(len(examples(8,d)),192)
        self.assertEqual(replace(m,streak=0),m)

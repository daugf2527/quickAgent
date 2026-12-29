import unittest

from r15_lab import LIMIT, Model, TABLE
from r16_interest import (DECAY, Interest, ZERO, access, impulse, label, period,
                          samples, scene, TEST_OFFSET, TRAIN, TRAIN_OFFSET)


class ObjectInterestTests(unittest.TestCase):
    def setUp(self):
        self.w = scene('silent',0)
        self.s = Interest((.8,)*8)

    def visit(self,j):
        self.s.step(j,self.w.kits[j],self.w.probes[j][self.s.models[j].n],None)

    def test_only_chosen_object_accumulates(self):
        self.visit(2)
        self.assertTrue(all(x==ZERO for j,x in enumerate(self.s.bound) if j!=2))
        self.assertEqual(self.s.global_trace,self.s.bound[2])
        self.assertEqual(self.s.bound[2],self.s.flat[2])

    def test_interruption_does_not_erase_evidence(self):
        self.visit(0)
        old = self.s.models[0],self.s.bound[0]
        self.assertTrue(any(old[1]))
        for _ in range(7):
            self.visit(1)
        self.assertEqual(self.s.models[0],old[0])
        self.assertEqual(self.s.flat[0],old[1])
        for v,d,x in zip(old[1],DECAY,self.s.bound[0]):
            self.assertAlmostEqual(v*d**7,x)

    def test_panel_assignment_and_pairing(self):
        self.assertEqual(self.w,scene('pause',0))
        self.assertEqual(self.w,scene('long_pause',0))
        self.assertEqual(scene('noise',3),scene('pause_noise',3))
        for k in ('pause','long_pause'):
            d = period(k)
            p = access(0,d)
            self.assertEqual(p[0],p[2*d])
            self.assertFalse(set(p[0]) & set(p[d]))
            self.assertEqual(len(p[d]),8)

    def test_model_has_no_access_to_future(self):
        other = Interest((.8,)*8)
        for t in range(5):
            self.assertEqual(self.s.row(0,1),other.row(0,1))
            self.visit(0)
            other.step(0,self.w.kits[0],self.w.probes[0][t],None)
        self.assertEqual(len(self.s.row(0,1)),37)
        self.assertLess(TRAIN_OFFSET+TRAIN,TEST_OFFSET)

    def test_exhaustion(self):
        for _ in range(LIMIT):
            self.visit(4)
        with self.assertRaises(ValueError):
            self.s.step(4,1,(1,0),None)

    def test_revocation_cancels_credit(self):
        m = Model(3,(0,),1)
        probes = [(i,TABLE[0][i]) for i in range(6)]
        probes[4] = (4,1-TABLE[0][4])
        self.assertEqual(label(m,probes,1),1.)
        self.assertEqual(label(m,probes,2),0.)
        before = m.probe(probes[3])
        self.assertEqual(impulse(before,before.probe(probes[4]))[4],1.)

    def test_offline_rows(self):
        rows = samples(7,(.8,)*8)
        self.assertEqual(rows,samples(7,(.8,)*8))
        self.assertTrue(all(len(x)==37 and 0<=v<=1 for x,v in rows))
        self.assertTrue(all(x[19:]==(0.,)*18 for x,_ in rows[:6]))


if __name__=='__main__':
    unittest.main()

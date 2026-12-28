import unittest
from r13_stream import ROUNDS, SIZE, downstream, observe, World
from r14_affect import SENSORS, TESTS, examples, feedback, world


class CausalFeedback(unittest.TestCase):
    def test_no_credit_for_blocked_descendant(self):
        row=(0,0,SIZE)
        links=downstream((0,0,3))
        self.assertEqual(feedback((),row,0,0,links)[0],1.)  # novel request
        self.assertEqual(feedback((row,),row,0,0,links)[0],0.)
        self.assertEqual(feedback((row,),row,1,1,links)[0],1.)

    def test_signal_extremes(self):
        old=(SIZE,0)
        now=(0,SIZE)
        links=downstream((0,0))
        self.assertEqual(feedback((old,),now,0,0,links),(1.,1.,0.,1.,0.,0.,1.,1.))
        self.assertEqual(feedback((old,),old,0,0,links),(0.,0.,1.,0.,1.,1.,0.,0.))

    def test_matched_prefix(self):
        for i in range(4):
            paired=[world(name,i) for name in TESTS]
            self.assertEqual(len({(w.graph,w.requests[:8]) for w in paired}),1)
            self.assertNotEqual(paired[0].requests,paired[3].requests)
            self.assertEqual(sorted(paired[3].requests),sorted(paired[-1].requests))
            self.assertEqual(paired[0].requests[17:],paired[-2].requests[17:])

    def test_teacher_only_changes_targets(self):
        from unittest.mock import patch
        w=world('train',1)
        altered=World(w.recipes,w.graph,w.topics,w.requests[:8]+w.requests[8:][::-1])
        x,h,y=examples(1)
        with patch('r14_affect.world',return_value=altered):
            xx,hh,yy=examples(1)
        self.assertEqual(x[:5],xx[:5])
        self.assertEqual(h[:8],hh[:8])
        self.assertNotEqual(y,yy)

    def test_bounds_and_centering(self):
        for i in range(5):
            x,h,y=examples(i)
            self.assertEqual(len(h),ROUNDS)
            self.assertEqual(len(x),len(y))
            self.assertTrue(all(len(row)==len(SENSORS) for row in h))
            self.assertTrue(all(0<=v<=1 for row in h for v in row))
            self.assertTrue(all(abs(sum(row))<1e-6 for row in y))

    def test_request_budget(self):
        for name in TESTS:
            w=world(name,1)
            self.assertEqual(len(w.requests),ROUNDS)
            self.assertTrue(all(sum(row)==SIZE for row in w.requests))
            self.assertEqual(len(w.graph),72)

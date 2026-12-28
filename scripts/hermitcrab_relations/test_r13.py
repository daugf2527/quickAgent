"""CPU-only streaming and learning-label invariants."""
import unittest
from r12_graph import available, bits, closure, discover
from r13_stream import (ROUNDS, SIZE, TESTS, downstream, examples, observe,
                        counterfactual, stream)


class StreamTests(unittest.TestCase):
    def test_paired_histories(self):
        for i in (0,1,19,1000):
            worlds=[stream(name,i) for name in TESTS]
            self.assertEqual(len({(w.recipes,w.requests[:8]) for w in worlds}),1)
            for w in worlds:
                self.assertEqual(len(w.requests),ROUNDS)
                self.assertTrue(all(sum(row)==SIZE for row in w.requests))
                self.assertEqual(discover(w.recipes),w.graph)

    def test_only_past_observed(self):
        commits=[]
        for name in TESTS:
            w=stream(name,20)
            links=downstream(w.graph)
            known=0
            actions=[]
            for t in range(9):
                opts=observe(w.graph,links,known,w.requests[:t])
                self.assertTrue(all(len(x)==17 for _,x in opts.values()))
                actions.append(opts)
                known|=1<<opts['foundation'][0]
            commits.append(actions)
        self.assertTrue(all(row==commits[0] for row in commits))

    def test_hidden_demand_is_not_novelty(self):
        # Lesson 2 depends on 1; a ticket for 2 makes 1 a known need.
        graph=(0,0,2,0)
        opts=observe(graph,downstream(graph),0,[(0,0,SIZE,0)])
        i,x=opts['foundation']
        self.assertEqual(i,1)
        self.assertEqual(x[15],0)
        self.assertEqual(opts['explore'][1][15],1)

    def test_all_proposals_are_legal(self):
        for name in TESTS:
            w=stream(name,7)
            links=downstream(w.graph)
            known=0
            for t in range(ROUNDS):
                opts=observe(w.graph,links,known,w.requests[:t])
                for i,_ in opts.values():
                    self.assertIn(i,available(w.graph,known))
                known|=1<<opts['history'][0]
            self.assertEqual(known.bit_count(),ROUNDS)

    def test_truncated_label(self):
        w=stream('train',12)
        links=downstream(w.graph)
        required=closure(w.graph)
        j=next(k for k,v in enumerate(w.requests[-1]) if v)
        known=required[j]^(1<<j)
        expected=sum(w.requests[-1][i] for i in bits(required[j]))/SIZE
        self.assertEqual(counterfactual(w,links,known,ROUNDS-1,j),expected)

    def test_centered_rewards(self):
        values=[y for _,y in examples(stream('train',5),17)]
        self.assertAlmostEqual(sum(values),0.)
        self.assertGreater(max(values),0.)
        self.assertLess(min(values),0.)

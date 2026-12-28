import json
from dataclasses import replace
import unittest

from r8_expr import exact_actions
from r9_memory import Case, check, required, stop_x, wake_x, pause_state, restore_state


def fixture():
    left = [('outer',0,'-','a','b','c','e'),('inner',0,'-','x','b','c','d')]
    right = [('bridge',0,'-','a','b','c','d')]
    q = (left,right)
    moves = [(1,0,0),(0,0,0),(0,0,1),(1,0,1)]
    needs = [required(q,m) for m in moves]
    return Case('unit','two',[],q,moves,needs,[4,3,2,1],(0,8),1)


class MemoryTests(unittest.TestCase):
    def test_no_target_as_feature(self):
        t = fixture()
        u = replace(t,answer=3,mode='other',uid='hidden')
        self.assertEqual(stop_x(t,()),stop_x(u,()))
        self.assertEqual(wake_x(t,(),0),wake_x(u,(),0))

    def test_both_needed(self):
        t = fixture()
        self.assertEqual(list(exact_actions(*t.q)),[t.moves[1]])
        for locked in [(0,),(8,),(0,8)]:
            with self.assertRaises(ValueError):
                check(t.q,t.moves[1],locked)
        self.assertTrue(check(t.q,t.moves[1],()))
        self.assertFalse(check(t.q,t.moves[2],()))

    def test_resume_and_skip_failed(self):
        t = replace(fixture(),missing=(0,))
        self.assertFalse(check(t.q,t.moves[0],t.missing))
        state = json.loads(json.dumps(pause_state(t,(0,),'policy')))
        self.assertFalse({'mode','answer'} & state.keys())
        u,tried = restore_state(state)
        self.assertEqual(tried,(0,))
        self.assertNotIn(0,u.available(tried,0))
        self.assertIn(1,u.available(tried,0))
        self.assertTrue(check(u.q,u.moves[1],()))

    def test_corrupt_frontier(self):
        state = pause_state(fixture(),(),'policy')
        state['frontier'] = [20]
        with self.assertRaises(ValueError):
            restore_state(state)

    def test_wrong_version(self):
        state = pause_state(fixture(),(),'policy')
        state['version'] = 10
        with self.assertRaises(ValueError):
            restore_state(state)

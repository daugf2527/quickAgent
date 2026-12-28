import unittest

from r8_expr import (LEVELS, exact_actions, example, expression, hit, make_split,
                     mirror, mul, poly, reveal, pair_features)


class TestExpression(unittest.TestCase):
    def test_order_matters(self):
        self.assertNotEqual(poly(mul('a','b')),poly(mul('b','a')))
        self.assertEqual(poly(mul(('+' ,'x','y'),'z')),poly(('+',mul('x','z'),mul('y','z'))))
        self.assertEqual(poly(('-',mul('x','y'),mul('x','y'))),{})

    def test_bridge_both_auxiliaries(self):
        for flip in (0,1):
            b = ('bridge',flip,'-','a','b','c','d')
            self.assertNotEqual(reveal(b,False),reveal(b,True))
            for alt in (False,True):
                self.assertEqual(poly(expression(b)),poly(('+',*reveal(b,alt))))

    def test_hidden_nonunique(self):
        # Equal under additive reordering, not syntactically the same.
        l = [('outer',0,'+','a','b','c','d')]
        r = [('factor',0,'+','a','b','c',None),('factor',0,'+','b','a','c',None)]
        self.assertFalse(hit(l[0],r[1]))
        self.assertEqual(len(list(exact_actions(l,r))),2)

    def test_generator_and_counterexamples(self):
        for tag in LEVELS:
            for l,r,i,j in make_split(tag,50):
                self.assertEqual(list(exact_actions(l,r)),[(i,j,int(not hit(l[i],r[j])))])
                for b in l+r:
                    self.assertEqual(mirror(mirror(expression(b))),expression(b))
                    for flag in (True,False):
                        x,y = example(b,flag)
                        self.assertEqual(poly(x)==poly(y),flag)

    def test_opaque_names(self):
        a = ('outer',0,'-','a','b','c','d')
        b = ('bridge',0,'-','a','b','c','e')
        def rename(t):
            return t[:3]+tuple('new_'+v for v in t[3:])
        self.assertEqual(pair_features(a,b),pair_features(rename(a),rename(b)))

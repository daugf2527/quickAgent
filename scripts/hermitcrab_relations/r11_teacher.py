"""Tiny untrusted teacher-response grammar. Never evaluate or import generated code."""
import ast
import json
import re
from r8_expr import poly

LHS = ('A+B','A*(B+C)','(A+B)*C','A-(B+C)')
OPS = {ast.Add:'+',ast.Sub:'-',ast.Mult:'*'}


def parse(text):
    if not isinstance(text,str) or not re.fullmatch(r'[ABC+*()\-]{1,48}',text):
        raise ValueError('invalid alphabet')
    def read(n):
        if isinstance(n,ast.Name) and n.id in ('A','B','C'):
            return n.id
        if isinstance(n,ast.BinOp) and type(n.op) in OPS:
            return (OPS[type(n.op)],read(n.left),read(n.right))
        raise ValueError('unsupported syntax')
    try:
        return read(ast.parse(text,mode='eval').body)
    except SyntaxError as e:
        raise ValueError('bad expression') from e


def validate(index,text):
    lhs,rhs = parse(LHS[index]),parse(text)
    if poly(lhs)!=poly(rhs) or lhs==rhs:
        raise ValueError('not a nontrivial ordered identity')
    return lhs,rhs


def library(path):
    records = json.loads(path.read_text())
    if [v['index'] for v in records]!=list(range(len(LHS))):
        raise ValueError('missing or duplicate lesson')
    return [validate(i,v['answer']) for i,v in enumerate(records)]


def match(term,pattern):
    if isinstance(pattern,str):
        return {pattern:term}
    if isinstance(term,str) or term[0]!=pattern[0]:
        return None
    a,b = match(term[1],pattern[1]),match(term[2],pattern[2])
    return None if a is None or b is None else {**a,**b}


def subst(term,bindings):
    if isinstance(term,str):
        return bindings[term]
    return term[0],subst(term[1],bindings),subst(term[2],bindings)


def rewrite(term,rule):
    if term is None:
        return None
    bindings = match(term,rule[0])
    return subst(rule[1],bindings) if bindings else term

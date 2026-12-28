"""R15 controlled curiosity lab: one binary probe per turn, held-out transfer rows."""
from dataclasses import dataclass
from itertools import combinations
from random import Random
from r13_stream import ROUNDS, stream

TRAIN=1024
TEST=96
LIMIT=8
HORIZON=4
WEIGHT=.35
MODES=('task','novelty','error','progress','discovery','combined')
SCENARIOS=('clean','rapid','burst','stable','noise','silent','drift')
# Three operations on an unordered pair of switches. The learner knows this
# hypothesis class, never the controller ID, stream type or distractor flags.
RULES=tuple((a,b,op) for a,b in combinations(range(4),2) for op in ('and','or','different'))


def apply(rule,x):
    a,b,op=rule
    p,q=(x>>a)&1,(x>>b)&1
    return int(p and q) if op=='and' else int(p or q) if op=='or' else int(p!=q)


TABLE=tuple(tuple(apply(r,x) for x in range(16)) for r in RULES)
ALL=tuple(range(len(TABLE)))


@dataclass(frozen=True)
class Lab:
    topics: tuple
    kits: tuple
    laws: tuple
    probes: tuple
    unseen: tuple


def lab(name,i):
    training=name=='train'
    if not training and name not in SCENARIOS:
        raise ValueError(name)
    key=(160000 if training else 260000)+i
    rnd=Random(key)
    order=rnd.sample(range(16),16)
    noise=rnd.sample(range(16),16)
    count=rnd.choice((0,4,8)) if training else {'clean':0,'noise':8}.get(name,4)
    kits=tuple(j//2 for j in order)
    laws=[]
    probes=[]
    unseen=[]
    for j in range(16):
        rg=Random(100*key+j)
        rid=rg.randrange(len(TABLE))
        states=rg.sample(range(16),16)
        laws.append(None if j in noise[:count] else rid)
        observations=[]
        for t,x in enumerate(states[:LIMIT]):
            y=rg.randrange(2) if laws[-1] is None else TABLE[rid][x]
            observations.append((x,y))
        probes.append(tuple(observations))
        unseen.append(tuple(states[LIMIT:]))
    # Identical first twelve rounds have NO external target, even in training.
    kind=rnd.choice(('train','rapid','rapid','stable','switch','return')) if training else name
    if kind not in ('train','rapid','stable','switch','return'):
        kind='rapid'
    topics=list(stream(kind,key).topics)
    topics[:12]=[None]*12
    if name=='silent':
        topics=[None]*ROUNDS
    if name=='burst':
        topics[21:]=[0]*(ROUNDS-21)
    if name=='drift':
        topics[12:]=Random(key+555).choices(range(8),k=ROUNDS-12)
    return Lab(tuple(topics),kits,tuple(laws),tuple(probes),tuple(unseen))


@dataclass(frozen=True)
class Model:
    n:int=0
    live:tuple=ALL
    streak:int=0
    error:float=.5
    progress:float=0.
    discovery:float=0.

    def verified(self):
        return self.streak>=2 and len(self.live)==1

    def probe(self,observation):
        x,y=observation
        prior=sum(TABLE[r][x] for r in self.live)/len(self.live) if self.live else .5
        loss=abs(prior-y)
        live=tuple(r for r in self.live if TABLE[r][x]==y)
        # A singleton is only a hypothesis. Require two SUBSEQUENT successes.
        streak=self.streak+1 if len(self.live)==1 and live else 0
        gain=self.error-loss if self.n else 0.
        discovery=float(streak==2)-float(self.verified() and not live)
        return Model(self.n+1,live,streak,loss,gain,discovery)

    def rewards(self):
        return (1/self.n**.5,self.error,self.progress,self.discovery)


def signals(m,matched):
    return (len(m.live)/len(ALL),m.error,float(not m.live),float(not m.verified()),
            float(m.verified()),m.progress,float(matched),1/m.n**.5)


def update(state,last,decay):
    return tuple(d*a+(1-d)*b for d,a,b in zip(decay,state,last))


def features(m,topic,past,state):
    # All candidate features depend only on observations through turn t-1.
    return (len(past)/ROUNDS,float(bool(past) and topic==past[-1]),past[-4:].count(topic)/4,
            past.count(topic)/ROUNDS,m.n/LIMIT,len(m.live)/len(ALL),float(not m.live),
            float(len(m.live)==1),min(m.streak,2)/2,m.error,m.progress,*state)


def returns(m,kit,probes,demands):
    # Offline counterfactual: spend up to four further trials on this device.
    # Credit only the change in observable certificates, not the hidden truth.
    was=int(m.verified())
    result=[0.]*5
    for obs,topic in zip(probes,demands):
        m=m.probe(obs)
        result[0]+=float(topic==kit)*(int(m.verified())-was)
        for i,v in enumerate(m.rewards(),1):
            result[i]+=v
    return tuple(v/HORIZON for v in result)


def examples(i,decay):
    w=lab('train',i)
    rng=Random(15000+i)
    models=[Model() for _ in w.kits]
    state=(0.,)*8
    rows=[]
    for t,topic in enumerate(w.topics):
        legal=[j for j,m in enumerate(models) if m.n<LIMIT]
        past=w.topics[:t]
        for j in rng.sample(legal,6):
            m=models[j]
            x=features(m,w.kits[j],past,state)
            y=returns(m,w.kits[j],w.probes[j][m.n:m.n+HORIZON],w.topics[t:t+HORIZON])
            rows.append((x,y))
        # Behavior is independent of counterfactual labels, including future needs.
        active=[j for j in legal if models[j].n and rng.random()<.8]
        j=rng.choice(active if active and rng.random()<.75 else legal)
        m=models[j]
        models[j]=m.probe(w.probes[j][m.n])
        state=update(state,signals(models[j],topic==w.kits[j]),decay)
    return rows

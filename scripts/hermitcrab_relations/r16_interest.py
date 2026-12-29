"""R16. Object-bound evidence traces, with no access to device laws or future requests."""
from math import log
from random import Random

from r15_lab import ALL, LIMIT, ROUNDS, Model, features, lab, signals, update

TRAIN, TEST = 1024, 96
TRAIN_OFFSET, TEST_OFFSET = 16000, 32000
SCENARIOS = ('silent', 'rapid', 'clean', 'noise', 'pause', 'pause_noise', 'long_pause')
CHANNELS = ('information', 'open_lead', 'corroboration', 'stall', 'contradiction', 'closure')
DECAY = (.82, .91, .9, .68, .94, .8)
ZERO = (0.,)*len(CHANNELS)


def scene(name, i):
    if name not in SCENARIOS:
        raise ValueError(name)
    env = {'pause':'silent', 'long_pause':'silent', 'pause_noise':'noise'}.get(name,name)
    return lab(env, TEST_OFFSET+i)


def access(i, period):
    # Switch between disjoint panels on a fixed clock, independently of actions.
    order = Random(160900+i).sample(range(16),16)
    return tuple(tuple(sorted(order[8*((t//period)%2):8*((t//period)%2+1)]))
                 if period else tuple(range(16)) for t in range(ROUNDS))


def period(name):
    return {'pause':3, 'pause_noise':3, 'long_pause':7}.get(name,0)


def impulse(before, after):
    a,b = len(before.live),len(after.live)
    gain = log(a/b)/log(len(ALL)) if a and b else 0.
    open_lead = bool(b) and not after.verified()
    return (gain, float(open_lead and b<=3), float(a==b==1),
            float(a==b and b>1), float(not b), float(after.verified()))


class Interest:
    """One global R15 context plus matched local/global evidence with a wall clock."""
    def __init__(self, decay):
        self.models = [Model() for _ in range(16)]
        self.past = []
        self.decay = decay
        self.context = (0.,)*8
        self.global_trace = ZERO
        self.bound = [ZERO]*16
        self.flat = [ZERO]*16
        self.last = [-1]*16

    def row(self, j, kit):
        base = features(self.models[j],kit,self.past,self.context)
        return base + self.global_trace + self.bound[j] + self.flat[j]

    def step(self, j, kit, observation, topic):
        before = self.models[j]
        if before.n>=LIMIT:
            raise ValueError('exhausted')
        after = before.probe(observation)
        change = impulse(before,after)
        self.global_trace = update(self.global_trace,change,DECAY)
        for k in range(16):
            if self.last[k]>=0 or j==k:
                self.bound[k] = update(self.bound[k],change if k==j else ZERO,DECAY)
        # Ablation: same update at observation time, no fading between visits.
        self.flat[j] = update(self.flat[j],change,DECAY)
        self.last[j] = len(self.past)
        self.models[j] = after
        self.past.append(topic)
        self.context = update(self.context,signals(after,topic==kit),self.decay)


def label(model, probes, remaining):
    """Offline certificate yield per probe; a contradiction after certification cancels credit."""
    if not model.live or model.verified():
        return 0.
    first = None
    for cost, obs in enumerate(probes[model.n:model.n+remaining],1):
        model = model.probe(obs)
        if not model.live:
            return 0.
        if model.verified() and first is None:
            first = cost
    return 1/first if first else 0.


def samples(i,decay):
    world = lab('train',TRAIN_OFFSET+i)
    rng = Random(1610000+i)
    state = Interest(decay)
    rows = []
    for t,panel in enumerate(access(i,rng.choice((0,0,2,3,4)))):
        legal = [j for j in panel if state.models[j].n<LIMIT]
        for j in rng.sample(legal,min(6,len(legal))):
            rows.append((state.row(j,world.kits[j]),label(state.models[j],world.probes[j],ROUNDS-t)))
        # Sample plausible, incomplete leads as well as distractors. Never act on labels.
        active = [j for j in legal if state.models[j].n and state.models[j].live
                  and not state.models[j].verified()]
        j = rng.choice(active if active and rng.random()<.72 else legal)
        state.step(j,world.kits[j],world.probes[j][state.models[j].n],world.topics[t])
    return rows

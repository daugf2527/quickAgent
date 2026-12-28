"""R14: observations follow a committed lesson. No current tickets in the gate."""
from random import Random
from r12_graph import bits
from r13_stream import World, ROUNDS, SIZE, downstream, observe, stream

SENSORS=('curiosity','surprise','boredom','frustration','satisfaction','progress','doubt','novelty')
ACTIONS=('foundation','immediate','explore')
TESTS=('stable','switch','shared','rapid','return','burst','irregular')
TRAIN=640
TEST=64
OFFSET=8000
BLOCK=2
HORIZON=12


def world(name,i):
    # A separate graph ID range for training. Reorder demand batches, not graph
    # edges. Test prefixes are paired; no scenario name is passed to the gate.
    if name=='train':
        j=4000+i
        rng=Random(140001+i)
        kind=i%5
        if kind==0:
            return stream('train',j)
        if kind==1:
            return stream(rng.choice(('switch','shared','return','stable')),j)
        w=stream('rapid',j)
        chunks=[(0,8)]+[(t,t+3) for t in range(8,ROUNDS,3)]
        rng.shuffle(chunks)
        order=[j for lo,hi in chunks for j in range(lo,hi)]
        if kind==3:
            rng.shuffle(order)
        elif kind==4:
            # Insert an unpredictable stable period after a volatile start.
            steady=stream('stable',j)
            end=rng.randrange(8,25)
            return World(w.recipes,w.graph,tuple(w.topics[t] for t in order[:end])+steady.topics[end:],
                         tuple(w.requests[t] for t in order[:end])+steady.requests[end:])
    elif name in ('burst','irregular'):
        w=stream('rapid',OFFSET+i)
        if name=='burst':
            steady=stream('stable',OFFSET+i)
            return World(w.recipes,w.graph,w.topics[:17]+steady.topics[17:],
                         w.requests[:17]+steady.requests[17:])
        # Variable-length revisits. Keep all 24 post-prefix demand batches.
        tail=list(range(8,ROUNDS))
        Random(150007+i).shuffle(tail)
        order=list(range(8))+tail
    elif name in TESTS:
        return stream(name,OFFSET+i)
    else:
        raise ValueError(name)
    return World(w.recipes,w.graph,tuple(w.topics[t] for t in order),tuple(w.requests[t] for t in order))


def feedback(past,row,known,lesson,links):
    """Eight bounded proxies, not labels for mental states. known precedes lesson."""
    new=known | (1<<lesson)
    covered=sum(row[i] for i in bits(new))/SIZE
    fresh=sum(v for i,v in enumerate(row) if v and not any(r[i] for r in past))/SIZE
    shock=1-sum(map(min,row,past[-1]))/SIZE if past else 0.
    expected=past[-1][lesson]/SIZE if past else 0.
    realized=row[lesson]/SIZE
    unlocked=sum(row[j] for j,need in links[lesson] if (need & ~new)==1<<j)/SIZE
    return (min(1.,unlocked+fresh*(1-covered)),shock,
            covered*(1-shock) if past else 0.,(1-covered)*(1-realized),covered,
            realized,max(0.,expected-realized),fresh)


def simulate(w,links,known,t,arm,steps):
    score=0
    for j in range(t,min(ROUNDS,t+steps)):
        options=observe(w.graph,links,known,w.requests[:j])
        action=options[arm][0]
        known|=1<<action
        score+=sum(w.requests[j][k] for k in bits(known))
    return score/(min(steps,ROUNDS-t)*SIZE)


def examples(i):
    # Compare sustained policies for <=12 steps, but deploy receding-horizon
    # decisions every two steps. Future demand appears ONLY in offline labels.
    w=world('train',i)
    links=downstream(w.graph)
    rng=Random(141005+i)
    known=0
    signals=[]
    x=[]
    y=[]
    for t in range(ROUNDS):
        past=w.requests[:t]
        opts=observe(w.graph,links,known,past)
        if t%BLOCK==0:
            x.append(opts['foundation'][1][:9])
            scores=[simulate(w,links,known,t,arm,HORIZON) for arm in ACTIONS]
            avg=sum(scores)/len(scores)
            y.append([10*(v-avg) for v in scores])
            # On-policy targets do not determine the behavior trajectory.
            mode=rng.choice(('foundation','foundation','immediate','explore'))
        action=opts[mode][0]
        signals.append(feedback(past,w.requests[t],known,action,links))
        known|=1<<action
    return x,signals,y

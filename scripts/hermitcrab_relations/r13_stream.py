"""R13 controlled 32-step curriculum. Policy receives only completed rounds."""
from dataclasses import dataclass
from random import Random
from r12_graph import available, bits, closure, histogram

ROUNDS, SIZE, HORIZON = 32, 24, 6
TRAIN, TEST = 512, 80
TESTS = ('stable','switch','shared','rapid','return')
ACTIONS = ('immediate','foundation','explore','history')


@dataclass(frozen=True)
class World:
    recipes: tuple
    graph: tuple
    topics: tuple
    requests: tuple


def stream(split, index):
    if split not in ('train', *TESTS):
        raise ValueError(split)
    # Paired test streams have identical graph, ticket table and first 8 rounds.
    seed = (1309001 if split=='train' else 2309009)+10007*index
    rng = Random(seed)
    raw = [(i,()) for i in range(4)]
    # Twelve reusable intermediates. Hub usage spans multiple domains.
    for i in range(12):
        raw.append((rng.choice('+-*'),tuple(rng.sample(range(4),rng.choice((1,2))))))
    pools = []
    hubs = rng.sample(range(4,16),12)
    for topic in range(8):
        main = hubs[topic]
        shared = hubs[8+topic%4]
        pool=[]
        for j in range(7):
            parents = (main,) if j in (0,4) else (shared,) if j==1 else (main,shared)
            if j==6:
                parents=(pool[2],)
            pool.append(len(raw))
            raw.append((rng.choice('+-*'),parents))
        pools.append(pool+[main,shared])
    ids=rng.sample(range(len(raw)),len(raw))
    recipes=[None]*len(raw)
    for i,(op,parents) in enumerate(raw):
        recipes[ids[i]]=op,tuple(ids[j] for j in parents)
    # Equivalent to the deletion probes, audited separately for each test graph.
    graph=tuple(sum(1<<j for j in parents) for _,parents in recipes)
    topics=[]
    if split=='train':
        while len(topics)<ROUNDS:
            opts=[i for i in range(8) if not topics or topics[-1]!=i]
            topics += [rng.choice(opts)]*rng.choice((2,3,4,6,8,10,16))
    else:
        blocks={'stable':[0]*3, 'switch':[1,2,3], 'shared':[4,1,5],
                'rapid':[1,2,3,4,5,6,7,1], 'return':[1,0,2,0,3,0]}[split]
        topics=[0]*8+[q for q in blocks for _ in range(24//len(blocks))]
    topics=tuple(topics[:ROUNDS])
    requests=[]
    for t,q in enumerate(topics):
        draws=Random(seed*1000+10*t+q)
        tickets=draws.choices(pools[q],weights=(8,6,5,4,3,2,2,1,1),k=SIZE)
        requests.append(histogram([ids[j] for j in tickets],len(ids)))
    return World(tuple(recipes),graph,topics,tuple(requests))


def downstream(graph):
    costs=closure(graph)
    links=[[] for _ in graph]
    for j,required in enumerate(costs):
        for i in bits(required ^ (1<<j)):
            links[i].append((j,required))
    return tuple(tuple(row) for row in links)


def frontier(graph,links,known,last):
    # Per-action: current tickets, best target per required step, total reachable
    # demand, and number of one-step unlocks (not demand weighted).
    out={}
    for i in available(graph,known):
        peak=last[i]
        gain=last[i]
        opens=0
        for j,need in links[i]:
            steps=(need & ~known).bit_count()
            if steps==2:
                opens+=1
            if last[j]:
                peak=max(peak,last[j]/steps)
                gain+=last[j]/steps
        out[i]=(last[i],peak,gain,opens)
    return out


def observe(graph,links,known,past):
    n=len(graph)
    t=len(past)
    last=past[-1] if t else (0,)*n
    freq=tuple(map(sum,zip(*past))) if t else last
    table=frontier(graph,links,known,last)
    def untouched(i):
        return not freq[i] and all(not freq[j] for j,_ in links[i])
    now=max(table,key=lambda i:table[i][0])
    plan=max(table,key=lambda i:table[i][1:])
    novel=[i for i in table if untouched(i)]
    explore=max(novel,key=lambda i:(len(links[i]),table[i][3])) if novel else plan
    history=max(table,key=lambda i:(freq[i],table[i][1]))
    def overlap(a,b):
        return sum(map(min,a,b))/SIZE
    window=past[-5:]
    recent=[overlap(a,b) for a,b in zip(window,window[1:])]
    context=[t/ROUNDS, sum(last[i] for i in bits(known))/SIZE,
             sum(recent)/max(1,len(recent)),recent[-1] if recent else 0.,
             sum(bool(v) for v in freq)/n,table[now][0]/SIZE,table[plan][1]/SIZE,
             table[plan][2]/SIZE,len(novel)/n]
    proposals={}
    for mode,i in zip(ACTIONS,(now,plan,explore,history)):
        direct,peak,gain,opens=table[i]
        # Same candidate gets the same features irrespective of its proposer.
        features=[direct/SIZE,peak/SIZE,gain/SIZE,opens/12,len(links[i])/24,
                  freq[i]/(SIZE*max(1,t)),float(untouched(i)),
                  sum(freq[j] for j,_ in links[i])/(SIZE*max(1,t))]
        proposals[mode]=(i,context+features)
    return proposals


def counterfactual(w,links,known,t,first):
    # Offline training label only. At each future step the common fallback
    # can see the previous demand, never the new one until after its choice.
    total=0
    stop=min(t+HORIZON,ROUNDS)
    for j in range(t,stop):
        if j==t:
            action=first
        else:
            table=frontier(w.graph,links,known,w.requests[j-1])
            action=max(table,key=lambda i:table[i][1:])
        known |= 1<<action
        total+=sum(w.requests[j][i] for i in bits(known))
    return total/(SIZE*(stop-t))


def examples(w,seed):
    rng=Random(seed)
    known=0
    links=downstream(w.graph)
    for t in range(ROUNDS):
        options=observe(w.graph,links,known,w.requests[:t])
        actions=dict(options.values())
        if len(actions)>1:
            gains=[counterfactual(w,links,known,t,i) for i in actions]
            avg=sum(gains)/len(gains)
            for x,y in zip(actions.values(),gains):
                yield x,10*(y-avg)
        mode=rng.choice(('foundation','foundation','immediate','explore','history'))
        known |= 1<<options[mode][0]

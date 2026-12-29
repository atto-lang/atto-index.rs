"""Bounded monotone dependency propagation, not arbitrary compiler convergence."""
import itertools
def require(ok):
    if not ok:raise AssertionError('fixed point invariant')
pairs=[(a,b) for a in range(3) for b in range(3) if a!=b]
count=0;max_rounds=0
for labels in itertools.product(range(4),repeat=6):
    edges=[(3*b+d-1,3*a+d%3) for (a,b),d in zip(pairs,labels) if d]
    closure=[1<<i for i in range(9)]
    for a,b in edges:closure[a]|=1<<b
    for k in range(9):
        for i in range(9):
            if closure[i]&(1<<k):closure[i]|=closure[k]
    for seed in range(8):
        initial=sum(1<<(3*i) for i in range(3) if seed&(1<<i));seen=initial;rounds=0
        while True:
            nxt=seen
            for a,b in edges:
                if seen&(1<<a):nxt|=1<<b
            if nxt==seen:break
            seen=nxt;rounds+=1
            require(rounds<=9)
        expected=0
        for i in range(9):
            if initial&(1<<i):expected|=closure[i]
        require(seen==expected)
        max_rounds=max(max_rounds,rounds);count+=1
require(count==32768)
print(f'{count}/{count} monotone fixed-point cases; max {max_rounds} growth rounds')

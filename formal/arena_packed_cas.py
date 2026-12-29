"""Finite sequentially-consistent CAS protocol model; not runtime or weak-memory evidence."""
from collections import deque
from dataclasses import dataclass, replace


@dataclass(frozen=True)
class State:
    phase: int = 0  # open, closing, reclaimed
    pins: int = 0
    freed: int = 0
    pc: tuple = (0, 0, 0, 0)  # two owners, closer, reclaimer
    snapshots: tuple = (None, None, None, None)


def update(s, i, pc, snapshot=None, **kw):
    pcs, snaps = list(s.pc), list(s.snapshots)
    pcs[i], snaps[i] = pc, snapshot
    return replace(s, pc=tuple(pcs), snapshots=tuple(snaps), **kw)


def transitions(s, mutant):
    current = (s.phase, s.pins)
    for i, pc in enumerate(s.pc):
        if i < 2:
            # Owner: load acquire, CAS acquire, held, load release, CAS release, done.
            if pc == 0:
                yield i, update(s, i, 1, current)
            elif pc == 1:
                phase, pins = s.snapshots[i]
                if phase != 0 or pins == 2:
                    yield i, update(s, i, 5)
                elif mutant == 'split_acquire':
                    yield i, update(s, i, 2, pins=s.pins + 1)
                elif current == (phase, pins):
                    yield i, update(s, i, 2, pins=pins + 1)
                else:
                    yield i, update(s, i, 0)
            elif pc == 2:
                yield i, update(s, i, 3, current)
            elif pc == 3:
                phase, pins = s.snapshots[i]
                if current == (phase, pins) and pins > 0 and phase < 2:
                    yield i, update(s, i, 5, pins=pins - 1)
                else:
                    yield i, update(s, i, 2)
        elif i == 2:  # closer
            if pc == 0:
                yield i, update(s, i, 1, current)
            elif pc == 1:
                phase, pins = s.snapshots[i]
                if phase != 0:
                    yield i, update(s, i, 2)
                elif current == (phase, pins):
                    yield i, update(s, i, 2, phase=1)
                else:
                    yield i, update(s, i, 0)
        else:  # reclaimer; retries until closing and drained
            if pc == 0:
                yield i, update(s, i, 1, current)
            elif pc == 1:
                phase, pins = s.snapshots[i]
                if phase == 1 and (pins == 0 or mutant == 'early_reclaim') and current == (phase, pins):
                    yield i, update(s, i, 2, phase=2, freed=s.freed + 1)
                else:
                    yield i, update(s, i, 0)


def invariant(s):
    held = sum(pc in (2, 3) for pc in s.pc[:2])
    return (0 <= s.pins <= 2 and s.pins == held and 0 <= s.phase <= 2
            and s.freed == int(s.phase == 2) and (s.phase != 2 or s.pins == 0))


def explore(mutant=None):
    start = State()
    todo = deque([start])
    seen = {start}
    edges = terminals = 0
    while todo:
        s = todo.popleft()
        if not invariant(s):
            return len(seen), edges, terminals, 'state'
        if s.pc == (5, 5, 2, 2):
            terminals += 1
            if s.phase != 2 or s.pins or s.freed != 1:
                return len(seen), edges, terminals, 'terminal'
        for i, t in transitions(s, mutant):
            edges += 1
            if t.phase < s.phase or (s.phase != 0 and t.pins > s.pins):
                return len(seen), edges, terminals, 'transition'
            if t not in seen:
                seen.add(t)
                todo.append(t)
    return len(seen), edges, terminals, None


if __name__ == '__main__':
    states, edges, terminals, error = explore()
    if error or not terminals:
        raise SystemExit(f'correct model failed: {error}')
    print(f'ARENA_PACKED_CAS_MODEL_PASS states={states} edges={edges} terminals={terminals} SC_MODEL_ONLY')
    for mutant in ('split_acquire', 'early_reclaim'):
        states, edges, terminals, error = explore(mutant)
        if not error:
            raise SystemExit(f'mutant survived: {mutant}')
        print(f'MUTANT_REJECTED {mutant} {error} states={states} edges={edges}')

"""Finite authorization contract oracle; not a proof of the Rust server."""
from itertools import product

NAMES = ('host', 'origin', 'bearer', 'content_type', 'fetch_site', 'route', 'shape')

def dispatch(bits):
    h, o, a, c, f, r, s = bits
    return (h and o and a and c and f) and r and s

states = list(product((False, True), repeat=len(NAMES)))
for bits in states:
    assert dispatch(bits) == (False not in bits), bits
    if dispatch(bits):
        assert all(bits)
for i, name in enumerate(NAMES):
    bad = [True] * len(NAMES)
    bad[i] = False
    assert not dispatch(bad)
    assert all(b for j, b in enumerate(bad) if j != i), name
print(f'{len(states)}/{len(states)} authorization states; {len(NAMES)}/{len(NAMES)} guard-removal witnesses')

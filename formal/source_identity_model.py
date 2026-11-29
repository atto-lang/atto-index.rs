"""Independent finite reference models, not execution of Rust or a general proof."""
import itertools, pathlib, tempfile, unicodedata, re
from collections import Counter
alphabet=['a','b','.','/','\\',':','\n','é','中']
rx=re.compile(r'[^/:\\\x00-\x1f\x7f-\x9f]+(?:/[^/:\\\x00-\x1f\x7f-\x9f]+)*\Z')
def admitted(p):
    return bool(p) and ':' not in p and '\\' not in p and not any(unicodedata.category(c)=='Cc' for c in p) and all(x not in ('','.','..') for x in p.split('/'))
def oracle(p):
    return bool(rx.fullmatch(p)) and all(x not in ('.','..') for x in p.split('/'))
count=0; valid=0; keys={}
for n in range(6):
    for chars in itertools.product(alphabet,repeat=n):
        p=''.join(chars);a=admitted(p);assert a==oracle(p),repr(p);count+=1
        if a:
            valid+=1;k=tuple(p.split('/'));assert k not in keys;keys[k]=p;assert '/'.join(k)==p
print(f'{count:,}/{count:,} path cases; {valid:,} admitted keys uniquely round-tripped')
streams=[list(x) for n in range(4) for x in itertools.product('abc',repeat=n)]
c=0
for l,r in itertools.product(streams,repeat=2):
    match=Counter(l)==Counter(r);oracle_match=sorted(l)==sorted(r);assert match==oracle_match
    for flags in itertools.product((False,True),repeat=6):
        candidate=match and all(flags)
        expected=not any(not x for x in flags) and oracle_match
        assert candidate==expected;c+=1
print(f'{c:,}/{c:,} finite parity-admission cases')

# Independent finite grammar oracle: all sequences of the four mode flags
# of length zero through five, including duplicate and mixed-mode forms.
from itertools import product, permutations
flags = ['--pr', '--base', '--head', '--remote']
legal = {seq for group in [('--pr',), ('--pr', '--remote'), ('--base', '--head')]
         for seq in permutations(group)}
checked = 0
for length in range(6):
    for seq in product(flags, repeat=length):
        seen = set(seq)
        admit = len(seq) == len(seen) and (
            ('--pr' in seen and not {'--base', '--head'} & seen)
            or ('--pr' not in seen and {'--base', '--head'} <= seen and '--remote' not in seen))
        assert admit == (seq in legal), seq
        checked += 1
print(f'PR flag grammar model: {checked} cases')

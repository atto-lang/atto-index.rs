"""Finite reference contract for asserted graph vocabulary, not Rust refinement."""
import itertools


def main():
    profiles = ('ordinary', 'facts', 'history')
    kinds = ('concept', 'file', 'symbol', 'commit', 'pr', 'test', 'spec', 'proof', 'repository')
    relations = ('defines', 'implements', 'changes', 'tests', 'proves', 'specifies', 'depends_on', 'equivalent_to', 'diverges_from', 'similar_to', 'supersedes', 'contradicts', 'calls')
    supported = {'facts': {('defines', 'file', 'symbol'), ('calls', 'symbol', 'symbol')}, 'history': {('changes', 'commit', 'file')}}
    cases = accepted = weak = 0
    for p, r, a, b, suggested in itertools.product(profiles, relations, kinds, kinds, (False, True)):
        actual = suggested or p == 'ordinary' or (r, a, b) in supported[p]
        expected = not (not suggested and p != 'ordinary' and (r, a, b) not in supported[p])
        if actual != expected:
            raise RuntimeError('vocabulary mismatch')
        cases += 1
        accepted += int(actual)
        weak += int(not actual)
    if (cases, accepted, weak) != (6318, 4215, 2103):
        raise RuntimeError((cases, accepted, weak))
    print(f'{cases} cases; {accepted} vocabulary-admitted; {weak} unsupported asserted combinations')


if __name__ == '__main__':
    main()

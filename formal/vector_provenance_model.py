"""Finite abstract provenance admission; not a Rust/Git refinement proof."""
from itertools import product


def admit(file, facts, requested):
    return file == requested and facts == (file[2], file[3])


def main():
    files = list(product(range(2), repeat=4))  # repo, commit, path, digest
    facts = list(product(range(2), repeat=2))  # path, digest
    cases = admitted = digest_mutants = commit_mutants = 0
    for file, fact, requested in product(files, facts, files):
        ok = admit(file, fact, requested)
        expected = all(a == b for a, b in zip(file, requested)) and fact[0] == file[2] and fact[1] == file[3]
        if ok != expected:
            raise RuntimeError("admission mismatch")
        if ok:
            admitted += 1
        if file[3] == requested[3] and fact[1] == file[3] and not ok:
            digest_mutants += 1
        if (file[0], file[2], file[3]) == (requested[0], requested[2], requested[3]) and fact == file[2:] and not ok:
            commit_mutants += 1
        cases += 1
    if (cases, admitted, digest_mutants, commit_mutants) != (1024, 16, 240, 16):
        raise RuntimeError("unexpected model cardinality")
    print(f"{cases} states; {admitted} admitted; {digest_mutants} digest-only mutant witnesses; {commit_mutants} commit-blind mutant witnesses")


if __name__ == "__main__":
    main()

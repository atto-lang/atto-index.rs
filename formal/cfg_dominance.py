"""Host-only bounded CFG/SSA dominance reference verifier.

No claim of extracting a complete CFG from any compiler. Phi inputs are uses
on incoming edges; ordinary uses must follow a same-block definition.
"""
from itertools import product


def reachable(graph, entry, omit=None):
    seen, todo = set(), [entry]
    while todo:
        v = todo.pop()
        if v == omit or v in seen:
            continue
        seen.add(v)
        todo.extend(graph[v])
    return seen


def dominance(graph, entry):
    nodes = set(graph)
    if entry not in nodes or any(not set(edges) <= nodes for edges in graph.values()):
        raise ValueError("invalid CFG")
    if reachable(graph, entry) != nodes:
        raise ValueError("unreachable blocks unsupported")
    pred = {v: {u for u in nodes if v in graph[u]} for v in nodes}
    dom = {v: ({entry} if v == entry else nodes.copy()) for v in nodes}
    while True:
        next_dom = {v: ({entry} if v == entry else
                        {v} | set.intersection(*(dom[p] for p in pred[v])))
                    for v in nodes}
        if next_dom == dom:
            return dom, pred
        dom = next_dom


def verify(graph, entry, definitions, ordinary, phis):
    """Definitions: (value, block, order); phi definitions have order -1.
    Ordinary uses: (value, block, order); phis: (result, {pred: value}).
    Nonnegative orders identify instructions; each is unique per block.
    """
    dom, pred = dominance(graph, entry)
    defs, slots = {}, set()
    for value, block, order in definitions:
        if value in defs or block not in graph or type(order) is not int or order < -1:
            return False
        if order >= 0 and (block, order) in slots:
            return False
        defs[value] = (block, order)
        slots.add((block, order))
    phi_results = set()
    for result, incoming in phis:
        if result in phi_results or result not in defs:
            return False
        block, order = defs[result]
        if block == entry or order != -1 or set(incoming) != pred[block]:
            return False
        phi_results.add(result)
        for edge, value in incoming.items():
            if value not in defs or defs[value][0] not in dom[edge]:
                return False
    if phi_results != {v for v, (_, order) in defs.items() if order == -1}:
        return False
    for value, block, order in ordinary:
        if value not in defs or block not in graph or type(order) is not int or order < 0:
            return False
        origin, position = defs[value]
        if origin not in dom[block] or (origin == block and position >= order):
            return False
    return True


def check(ok):
    if not ok:
        raise AssertionError("dominance reference mismatch")


def main():
    # Every directed four-node graph, including self edges. The independent
    # oracle removes a proposed dominator and checks reachability from entry.
    graphs = pairs = edge_uses = 0
    nodes = range(4)
    for bits in product((False, True), repeat=16):
        graph = {u: {v for v in nodes if bits[u * 4 + v]} for u in nodes}
        if reachable(graph, 0) != set(nodes):
            continue
        dom, pred = dominance(graph, 0)
        graphs += 1
        for d, v in product(nodes, repeat=2):
            expected = v not in reachable(graph, 0, omit=d)
            check((d in dom[v]) == expected)
            check(verify(graph, 0, [("x", d, 0)], [("x", v, 1)], []) == expected)
            pairs += 1
        for block in (1, 2, 3):
            for d in nodes:
                # All phi incoming edges use x; compare to independent
                # reachability, including loop-carried and back-edge cases.
                incoming = {p: "x" for p in pred[block]}
                expected = all(p not in reachable(graph, 0, omit=d) for p in incoming)
                check(verify(graph, 0, [("x", d, 0), ("y", block, -1)], [],
                             [("y", incoming)]) == expected)
                edge_uses += 1
    diamond = {0: {1, 2}, 1: {3}, 2: {3}, 3: set()}
    defs = [("x", 1, 0), ("y", 2, 0), ("z", 3, -1)]
    check(verify(diamond, 0, defs, [("z", 3, 0)], [("z", {1: "x", 2: "y"})]))
    check(not verify(diamond, 0, defs, [], [("z", {1: "x", 2: "x"})]))
    check(not verify(diamond, 0, defs, [], [("z", {1: "x"})]))
    check(not verify(diamond, 0, defs, [], [("z", {1: "x", 2: "y", 0: "x"})]))
    check(not verify(diamond, 0, defs, [], []))
    check(not verify(diamond, 0, [("x", 0, 2)], [("x", 0, 1)], []))
    check(not verify(diamond, 0, [("x", 0, 2)], [("x", 0, 2)], []))
    check(not verify(diamond, 0, [("x", 0, 2), ("x", 1, 0)], [], []))
    check(not verify(diamond, 0, [("x", 0, 2), ("y", 0, 2)], [], []))
    check(not verify(diamond, 0, [("x", 0, -1)], [], [("x", {})]))
    print(f"CFG_DOMINANCE_MODEL_PASS graphs={graphs} ordinary={pairs} phi={edge_uses} negative_positive=10")


if __name__ == "__main__":
    main()

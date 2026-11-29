# CFG and SSA dominance reference contract (bounded, host-only)

This is an executable specification for an eventual compiler-generated CFG
certificate. It is not a compiler CFG exporter, a complete SSA verifier, or a
proof that any producer's graph corresponds to executable code.

* All represented blocks must be reachable from one entry; unsupported
  unreachable blocks reject rather than disappear.
* Each SSA value has exactly one definition. Ordinary uses are dominated by
  that definition and same-block uses strictly follow it.
* A phi result is defined at block entry; a phi input is a use on the
  incoming predecessor edge, not an ordinary use in the join block.
* Phi predecessor inventory is exact, with no omitted or foreign edges.
* The model admits only one value-producing definition per ordinary
  instruction, and does not model parallel edges or instruction effects.

The iterative predecessor-intersection algorithm is compared with a separate
reachability-by-removal oracle over every directed four-block graph. There
are 38,912 reachable graphs, 622,592 ordinary-use cases, 466,944 phi-edge
cases and ten explicit positive/negative checks. Both normal and optimized
Python execution passed locally. These counts are bounded tests, not an
unbounded machine-checked theorem.

Run:

    python3 -B formal/cfg_dominance.py
    python3 -B -O formal/cfg_dominance.py

Next: specify canonical block and edge IDs, explicit terminator and
instruction inventories, phi type checking, exception and cleanup edges,
and independently bind certificates to the checked HIR/MIR and guest
artifact digest. Do not claim ownership, zero-GC or AOT correctness based
on dominance alone. No guest runtime dependencies.

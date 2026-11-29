# Scoped declaration parity

`atto-index parity-declarations SOURCE LEFT.jsonl RIGHT.jsonl` compares
closed top-level synchronous int/bool value-parameter declarations and
return types (including void). It independently hashes SOURCE, requires
matching unit paths and different declared compiler identities, and checks
the complete parameter inventory, parameter names, types and positions in
the signature. Function IDs must be qname/arity (ambiguous overload and
linked/qualified identities are unsupported in this profile).

The result always includes `full_fact_parity: false`. Body, control flow,
lineage, ownership, effects, runtime and guest artifact equivalence are
not checked. This allows an LLVM partial producer to be tested against the
existing Java and Rust streams without pretending missing body facts agree.
The existing `parity` command is unchanged. The source digest and declared
producer fields are not independent executable attestation.

The regression suite's reduced LLVM-shaped stream is synthetic, derived
from the stored Rust fixture; it tests the comparator only. Run the real
LLVM producer in atto-source.llvm #1193 before claiming LLVM parity.

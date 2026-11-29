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

## Independently executed three-producer gate
Run `ATTOC=/path/attoc JAVA_CP=/path/classes:/path/deps LLVM_ATTOC=/path/oreslang-llvmc ATTO_INDEX=/path/atto-index python3 tests/parity/triad.py` with pinned local builds. The two portable sources are independently specified against ordered declaration inventories. All three producers must exit successfully, bind their output to the exact source, match the expected inventory and pass all three pairwise comparator checks per fixture. The harness emits fact/executable digests only after all checks succeed; no committed fixture is rewritten. It is opt-in because the index repository cannot build private compiler dependencies automatically. The report covers declaration parity only and does not attest the Java classpath, dynamically loaded dependencies, or guest execution.

The triad harness now rejects duplicate JSON keys, nonfinite constants and numeric/Boolean type confusion. Pairwise comparator results must bind the exact source digest, logical unit, ordered producer identities, declaration counts and empty difference inventory. Source and emitted facts are rechecked after comparison. These checks do not attest a malicious tool or changes reverted before rechecking. Run `python3 tests/parity/triad_admission.py` for the isolated admission regression suite.

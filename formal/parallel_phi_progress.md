# Parallel-copy progress argument

This is an abstract finite-map scheduler proof, not verification of native register allocation or emitted machine instructions.

Let P be the finite set of pending destinations. Each has exactly one current source. Let m = |P|, c count distinct source slots in P, e count source occurrences outside P, and r count repeated internal occurrences beyond the first. Counting occurrences gives m = c + e + r. Scratch is outside P, so scratch liveness implies e >= 1.

If c < m, some destination is not a source of any pending copy; the free step is legal and removes exactly one pending destination. If c = m > 0, e = r = 0 and every member of P occurs exactly once as a source. Thus the sources form a permutation of P, scratch is dead, and saving any destination and redirecting its pending source occurrence to scratch removes that destination from the internal-source set, creates one external occurrence, and makes scratch live. This makes a free step available.

Use the natural-number rank 2*m - live, where live is 0 or 1 according to whether any pending source references scratch. A free step lowers m by one and can change live by at most one; a cycle save leaves m unchanged and changes live from 0 to 1. Both strictly lower rank. Rank is nonnegative and is zero exactly when P is empty. Since a legal step exists whenever P is nonempty, the abstract scheduler terminates in at most 2*m_initial moves. This is a conservative bound; the finite-map oracle also checks a tighter budget for widths 3–5.

The pointwise preservation laws in parallel_phi_induction.smt2 complement this progress argument. The SMT model here checks the arithmetic consequences of counting and transition premises, not the derivation of the finite-set counting identity from an implementation. The finite-set argument above supplies that bridge at the abstract algorithm level. Production compiler premise enforcement, native register aliasing and exception paths still require refinement evidence.

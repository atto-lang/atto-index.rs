# Scalar qualification matrix

Run `node formal/scalar_qualification_matrix_test.mjs`.

The host-only gate checks exactly one observation for every independently planned fixture/backend pair. The caller independently supplies the expected source digest and scalar result, exact compiler commit/tree, successful run/job identity, execution mode and artifact digests observed through trusted CI. It checks receipt identity, actual guest scalar value and the existing independent CFG evaluator. Missing/duplicate cells, stale identities, evaluator disagreement, inconclusive runs and exit values outside the 0..255 OS status domain are not qualified. A receipt is bounded before JSON parsing (UTF-16 code-unit limit, not a byte cap).

This gate does not authenticate a CI service or validate signatures, hash actual artifact bytes, attest that a supplied execution took place, or establish compiler lowering completeness. It must not consume expectations derived solely from the untrusted receipt. Qualification is for observed normal-flow scalar behavior only, not full language equivalence, native allocation, ownership or AOT certification. Test suite: two accepted synthetic matrices and 21 negative controls.

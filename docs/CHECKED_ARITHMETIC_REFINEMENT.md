# Checked arithmetic finite-width refinement

Run `node formal/checked_arithmetic_refinement.mjs`. The model compares sign-bit addition/subtraction overflow rules and sign-extension of a double-width multiplication product against an independent mathematical-integer range oracle. Every operand bit pattern at widths 2 through 8 is covered; signed 64-bit tests use 13 boundary values. Negation is modeled as subtraction from zero.

Executed 87,376 exhaustive small-width operand pairs, 263,143 operation comparisons including 508 negations and 507 i64 boundary cases; 125,802 overflow outcomes. Four mutation witnesses demonstrate sensitivity to ignored/inverted overflow flags, reversed subtraction operands and a sign-only multiplication check.

This is a finite reference model, not a mechanized all-width theorem, LLVM intrinsic implementation proof, trap-lowering completeness or production guest certification. The actual compiler CFG must independently establish the exact guarded trap pattern before treating an instruction as checked arithmetic.

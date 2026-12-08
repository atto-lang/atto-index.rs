# Pinned frame and cleanup reference model

This conservative, host-only protocol model covers a single frame, up to two distinct resources acquired once, one lexical loan per resource, pin/unpin, suspend/resume, and return/throw/cancel with LIFO destruction. A loan can survive suspension only in a pinned frame. Pinning precedes borrowing for that profile; unpinning or relocation with live loans is rejected. On unwind, the modeled lexical loans end before any resource is destroyed. No escaping loans, races, reborrows, actor transfers, partial initialization, nested frames or actual compiler lowering are modeled. These are proposed certificate obligations, not a change to the Atto language spec.

Every reachable abstract state and operation is compared with a separate phase-indexed successor relation. Each unwinding state has a bounded cleanup-to-completion witness. Four deliberately incorrect transitions (unpin-live, suspend-unpinned, FIFO destruction, skip-cleanup) must disagree with the oracle.

Executed result: `{"reachable_states":125,"transitions":2000,"accepted":265,"rejected":1735,"terminal_states":15,"cleanup_completion_checks":81,"detected_mutations":["fifo","skip_cleanup","suspend_unpinned","unpin_live"]}`.

Run `node formal/pinned_frame_cleanup_model.mjs`. This proves exhaustive safety within the finite transition system only. It does not prove scheduler fairness, actual destructor execution, real concurrent cancellation, zero-GC or complete AOT.

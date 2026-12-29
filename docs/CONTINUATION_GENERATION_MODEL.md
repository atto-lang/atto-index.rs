# Continuation generation arbitration

Run `node formal/continuation_generation_model.mjs`.

This host-only model extends the earlier single-suspension model to three non-wrapping generations of one frame and two independently interleaved resume/cancel claimants. A claimant reads a generation ticket, then atomically attempts to claim the suspended frame. Resumption can re-suspend before any cleanup, advancing the generation. A stale ticket must never claim a later suspension. The exclusive winning claimant owns two abstract retirement obligations; completion requires zero debt.

An independently structured phase-indexed reference relation checks all reachable attempted transitions, including refused actions. Invariants check one successful claim per completed generation, conservation and terminal cleanup; completion witnesses establish possibility, not fairness or liveness. Mutation controls omit the generation comparison, reuse a generation, permit loser cleanup, and finish early.

Executed finite model: 75 reachable states, 675 attempted transitions, 122 accepted actions, 6 stale-ticket rejections, 12 terminal states, 31 states at the maximum generation, 45 cleanup completion witnesses, four detected mutations. No production runtime, weak-memory, arbitrary generation width/wrap, multi-frame reclamation, destructor order, cancellation of a running frame, or compiler refinement proof. Exhaustion is modeled as refusing further re-suspension. No guest dependencies.

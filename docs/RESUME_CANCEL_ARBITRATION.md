# Resume/cancel arbitration reference model

Run `node formal/resume_cancel_arbitration_model.mjs`.

The model starts with one suspended frame, two competing claimants and two cleanup obligations. Each claimant has a separately interleavable read and compare/exchange action. The winning claimant has exclusive responsibility for retiring both obligations and publishing completion; a successful resume is abstracted as eventual completion by the resumer. A separate phase-indexed relation checks every reachable transition. Mutants for accepting a stale CAS snapshot, allowing a losing claimant to retire resources, and finishing with outstanding obligations must all differ from the reference relation.

Executed finite reference result: 30 reachable states, 240 attempted transitions, 52 accepted, 8 terminal states, 18 cleanup completion witnesses, three detected mutants.

This is a bounded sequentially consistent atomic-CAS model. It neither specifies nor proves scheduler fairness, weak memory behavior, actual destructor ordering, arbitrary resumed execution, cancellation of a running frame, repeated suspensions, ABA protection or compiler refinement. It complements the ownership join and pinned-frame models; it does not qualify an Atto backend or add a guest dependency.

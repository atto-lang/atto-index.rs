# Ownership and loan join reference model

This bounded executable specification models one initially live resource, two possible owner locations, two loan slots, moves, shared/exclusive loans, reads/writes, releases, drop and suspension. Suspension with any active loan is deliberately rejected in this restricted profile; pinned continuation loans, reborrows, aliasing, multiple allocations, exceptions, actor transfer and actual compiler lowering are not modeled. A strict control-flow join requires equal resource and loan states; this is sufficient but not necessary for general safe programs.

The worklist enumerates the complete reachable state closure for this finite machine and compares every transition with a capability-set oracle. It also compares two branch traces (each at most two operations) and a shared suffix (at most one operation) to independent path replay. A terminating resource obligation is satisfied only when the unique owner is consumed by one drop with no loans. The model allows a live resource at intermediate points; no eventual termination proof is claimed.

Executed results: `{"reachable_states":13,"transitions":247,"admitted":57,"rejected":190,"branch_pairs":145161,"admitted_joins":561,"branch_suffix_cases":2903220,"terminal_cases":445}`.

Run `node formal/ownership_loan_join_model.mjs`. No production compiler certificate binding, whole-program ownership proof, zero-GC proof or guest runtime change.

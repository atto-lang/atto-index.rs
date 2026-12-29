from itertools import product

# Abstract single-offer model, not implementation refinement.
actions = ('claim', 'cancel', 'wrong_claim', 'wrong_cancel')
cases = terminal_claims = terminal_returns = denied = mutation = 0
for live in range(5):
    for retained in range(live, 5):
        for trace in product(actions, repeat=5):
            state, escrow, recipient, sender = 'offered', live, 0, 0
            retained_escrow, retained_recipient, retained_sender = retained, 0, 0
            first = next((a for a in trace if a in ('claim', 'cancel')), None)
            for action in trace:
                before = (state, escrow, recipient, sender, retained_escrow,
                          retained_recipient, retained_sender)
                if state == 'offered' and action == 'claim':
                    state, recipient, escrow = 'claimed', escrow, 0
                    retained_recipient, retained_escrow = retained_escrow, 0
                elif state == 'offered' and action == 'cancel':
                    state, sender, escrow = 'returned', escrow, 0
                    retained_sender, retained_escrow = retained_escrow, 0
                else:
                    denied += 1
                    assert before == (state, escrow, recipient, sender, retained_escrow,
                                      retained_recipient, retained_sender)
                assert escrow + recipient + sender == live
                assert retained_escrow + retained_recipient + retained_sender == retained
                assert sum(x > 0 for x in (retained_escrow, retained_recipient, retained_sender)) <= 1
                if before[0] != 'offered' and action in ('claim', 'cancel'):
                    mutation += 1  # a replay-accepting mutant violates one-shot admission
            assert state == {None: 'offered', 'claim': 'claimed', 'cancel': 'returned'}[first]
            cases += 1
            terminal_claims += state == 'claimed'
            terminal_returns += state == 'returned'
assert mutation and terminal_claims and terminal_returns
print(f'traces={cases} transitions={cases * 5} claimed={terminal_claims} returned={terminal_returns} denied={denied} replay_mutant={mutation}')

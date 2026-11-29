"""Independent finite receipt-admission oracle; not execution of Rust."""
import itertools
count=accepted=rejected=0
# Each field is independent; outcome is accepted/rejected/unknown.
for code,outcome,identity,hash_ok,path_ok,exists in itertools.product([None,-1,0,1,2,3,124,137,255],['accepted','rejected','unknown'],*[ [False,True] ]*4):
    candidate = exists and identity and hash_ok and path_ok and ((code==0 and outcome=='accepted') or (code==1 and outcome=='rejected'))
    allowed = {(0,'accepted'),(1,'rejected')}
    oracle = all((identity,hash_ok,path_ok,exists)) and (code,outcome) in allowed
    assert candidate==oracle
    count+=1
    accepted+=candidate and outcome=='accepted'
    rejected+=candidate and outcome=='rejected'
assert (count,accepted,rejected)==(432,1,1)
print(f'{count}/{count} admission cases; {accepted} accepted, {rejected} rejected facts, {count-accepted-rejected} withheld')

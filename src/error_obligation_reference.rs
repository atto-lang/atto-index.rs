//! Bounded single-invocation error-obligation reference, not a proof or producer.
//! Exact nominal equality here is a restricted model, not Atto catch semantics.
use crate::error_flow_reference::{BoundaryKind, RecoverableEvent};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_SLOTS: usize = 4;
const MAX_NODES: usize = 256;
const MAX_EDGES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Obligation {
    pub channel: RecoverableEvent,
    /// Opaque digest of a declared nominal identity, not authenticated type evidence.
    pub nominal: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Pass,
    Issue(usize),
    Claim { slot: usize, channel: RecoverableEvent, nominal: String },
    Discharge(usize),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit { Return, ErrorResponse, Transfer(usize), Panic, Cancel, Gap }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node { Step { action: Action, targets: Vec<usize> }, Exit(Exit) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State { Fresh=0, Pending=1, Claimed=2, Discharged=3 }
fn state(bits: usize, slot: usize) -> State {
    match (bits>>(slot*2))&3 {
        0=>State::Fresh, 1=>State::Pending, 2=>State::Claimed, _=>State::Discharged,
    }
}
fn set(bits: usize, slot: usize, next: State) -> usize {
    (bits & !(3<<(slot*2))) | ((next as usize)<<(slot*2))
}
fn live(s: State) -> bool { matches!(s, State::Pending|State::Claimed) }
fn digest(s: &str)->bool {
    s.len()==64 && s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Finding {
    Reissued, ClaimNotPending, ClaimIdentityMismatch, DischargeNotClaimed,
    OutstandingAtReturn, OutstandingAtResponse, TransferNotLive,
    ClosedTransfer, OtherOutstandingAtTransfer, PanicCleanupUnknown,
    CancelCleanupUnknown, Gap,
    /// Candidate terminal only; never a verified proof of successful handling.
    ReturnWithoutLive, ResponseWithoutLive, CallableTransferCandidate,
}
/// Shortest structural evidence for a finding and (where applicable) one
/// obligation slot. State and path are pre-action at the finding node.
/// Slot IDs are local to this inventory; they are not source or runtime IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindingWitness {
    pub finding: Finding,
    pub slot: Option<usize>,
    pub node: usize,
    pub pending_slots: Vec<usize>,
    pub claimed_slots: Vec<usize>,
    pub node_count: usize,
    pub nodes: Option<Vec<usize>>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub findings: BTreeSet<Finding>,
    pub witnesses: Vec<FindingWitness>,
    pub reachable_states: usize,
    pub possible_cycle: bool,
    pub complete: bool,
    pub proof_available: bool,
}

fn advance(bits:usize, action:&Action, inventory:&[Obligation])->Result<usize,Finding>{
    match action {
        Action::Pass=>Ok(bits),
        Action::Issue(slot)=>if state(bits,*slot)==State::Fresh{
            Ok(set(bits,*slot,State::Pending))
        }else{Err(Finding::Reissued)},
        Action::Claim{slot,channel,nominal}=>{
            if state(bits,*slot)!=State::Pending{return Err(Finding::ClaimNotPending);}
            let expected=&inventory[*slot];
            if expected.channel!=*channel||expected.nominal!=*nominal{return Err(Finding::ClaimIdentityMismatch);}
            Ok(set(bits,*slot,State::Claimed))
        }
        Action::Discharge(slot)=>if state(bits,*slot)==State::Claimed{
            Ok(set(bits,*slot,State::Discharged))
        }else{Err(Finding::DischargeNotClaimed)},
    }
}

fn record(
    witnesses:&mut BTreeMap<(Finding,Option<usize>),FindingWitness>,
    finding:Finding,slot:Option<usize>,s:usize,width:usize,slots:usize,
    predecessor:&[Option<usize>],max_nodes:usize,
){
    if witnesses.contains_key(&(finding,slot)){return;}
    let bits=s%width;
    let mut cursor=s;
    let mut node_count=1;
    let mut path=vec![s/width];
    while let Some(p)=predecessor[cursor]{
        node_count+=1;
        if node_count<=max_nodes{path.push(p/width);}
        cursor=p;
    }
    let nodes=if node_count<=max_nodes{path.reverse();Some(path)}else{None};
    witnesses.insert((finding,slot),FindingWitness{finding,slot,node:s/width,
        pending_slots:(0..slots).filter(|&i|state(bits,i)==State::Pending).collect(),
        claimed_slots:(0..slots).filter(|&i|state(bits,i)==State::Claimed).collect(),
        node_count,nodes});
}

/// All slots represent one occurrence per invocation. Reissue is a finding,
/// not a silent reset: recurring loop events require a richer identity model.
/// The supplied graph is always partial/unattested; no positive proof result.
pub fn analyze(inventory:&[Obligation], nodes:&[Node], boundary:BoundaryKind)->Result<Report,String>{
    analyze_with_witness_budget(inventory,nodes,boundary,64)
}

/// The witness budget affects display only, never reachability or findings.
pub fn analyze_with_witness_budget(inventory:&[Obligation], nodes:&[Node], boundary:BoundaryKind,
    max_nodes:usize)->Result<Report,String>{
    if !(1..=128).contains(&max_nodes){return Err("obligation witness display budget".into());}
    if inventory.len()>MAX_SLOTS||nodes.is_empty()||nodes.len()>MAX_NODES{
        return Err("obligation graph budget".into());
    }
    if inventory.iter().any(|o|!digest(&o.nominal)){return Err("invalid nominal identity".into());}
    let mut edge_count=0usize;
    for node in nodes{
        match node{
            Node::Step{action,targets}=>{
                edge_count=edge_count.checked_add(targets.len()).ok_or("edge overflow")?;
                if targets.is_empty()||edge_count>MAX_EDGES||
                    targets.iter().any(|&t|t>=nodes.len())||
                    targets.windows(2).any(|w|w[0]>=w[1]){
                    return Err("invalid obligation edges".into());
                }
                match action{
                    Action::Pass=>{},
                    Action::Issue(s)|Action::Discharge(s) if *s<inventory.len()=>{},
                    Action::Claim{slot,nominal,..} if *slot<inventory.len()&&digest(nominal)=>{},
                    _=>return Err("invalid obligation action".into()),
                }
            }
            Node::Exit(Exit::Transfer(s)) if *s>=inventory.len()=>return Err("invalid transfer slot".into()),
            _=>{},
        }
    }
    let width=1usize<<(inventory.len()*2);
    let mut seen=vec![false;nodes.len()*width];
    let mut indegree=vec![0usize;seen.len()];
    let mut predecessor=vec![None;seen.len()];
    let mut successors=vec![Vec::new();seen.len()];
    let mut q=VecDeque::from([0usize]);
    seen[0]=true;
    let mut witnesses=BTreeMap::new();
    while let Some(s)=q.pop_front(){
        let id=s/width;
        let bits=s%width;
        let mut emit=|f,slot|record(&mut witnesses,f,slot,s,width,inventory.len(),&predecessor,max_nodes);
        match &nodes[id]{
            Node::Step{action,targets}=>match advance(bits,action,inventory){
                Err(f)=>{
                    let slot=match action{Action::Issue(i)|Action::Discharge(i)=>Some(*i),
                        Action::Claim{slot,..}=>Some(*slot),Action::Pass=>None};
                    emit(f,slot);
                },
                Ok(next_bits)=>for &t in targets{
                    let next=t*width+next_bits;
                    successors[s].push(next);
                    indegree[next]+=1;
                    if !seen[next]{seen[next]=true;predecessor[next]=Some(s);q.push_back(next);}
                },
            },
            Node::Exit(exit)=>{
                let live_slots:Vec<_>=(0..inventory.len()).filter(|&i|live(state(bits,i))).collect();
                match exit{
                    Exit::Return|Exit::ErrorResponse=>{
                        let (empty,nonempty)=if *exit==Exit::Return{
                            (Finding::ReturnWithoutLive,Finding::OutstandingAtReturn)
                        }else{(Finding::ResponseWithoutLive,Finding::OutstandingAtResponse)};
                        if live_slots.is_empty(){emit(empty,None);}
                        for &slot in &live_slots{emit(nonempty,Some(slot));}
                    },
                    Exit::Transfer(slot)=>{
                        let selected=live(state(bits,*slot));
                        if !selected{emit(Finding::TransferNotLive,Some(*slot));}
                        if boundary==BoundaryKind::Closed{emit(Finding::ClosedTransfer,Some(*slot));}
                        for &other in &live_slots{
                            if other!=*slot{emit(Finding::OtherOutstandingAtTransfer,Some(other));}
                        }
                        if selected&&live_slots.len()==1&&boundary==BoundaryKind::Callable{
                            emit(Finding::CallableTransferCandidate,Some(*slot));
                        }
                    }
                    Exit::Panic=>emit(Finding::PanicCleanupUnknown,None),
                    Exit::Cancel=>emit(Finding::CancelCleanupUnknown,None),
                    Exit::Gap=>emit(Finding::Gap,None),
                }
            }
        }
    }
    let reachable_states=seen.iter().filter(|&&v|v).count();
    for (i,&v) in seen.iter().enumerate(){if v&&indegree[i]==0{q.push_back(i);}}
    let mut removed=0;
    while let Some(s)=q.pop_front(){
        removed+=1;
        for &next in &successors[s]{
            indegree[next]-=1;
            if indegree[next]==0{q.push_back(next);}
        }
    }
    let findings=witnesses.keys().map(|(f,_)|*f).collect();
    Ok(Report{findings,witnesses:witnesses.into_values().collect(),reachable_states,possible_cycle:removed!=reachable_states,
        complete:false,proof_available:false})
}

#[cfg(test)]
mod tests{
    use super::*;
    fn obligation(channel:RecoverableEvent,nominal:char)->Obligation{
        Obligation{channel,nominal:nominal.to_string().repeat(64)}
    }
    fn step(action:Action,targets:&[usize])->Node{Node::Step{action,targets:targets.to_vec()}}
    fn claim(slot:usize,o:&Obligation)->Action{Action::Claim{slot,channel:o.channel,nominal:o.nominal.clone()}}
    #[test]
    fn claim_is_not_discharge_and_other_origin_is_preserved(){
        let a=obligation(RecoverableEvent::Throw,'a');
        let b=obligation(RecoverableEvent::Throw,'a');
        let g=[step(Action::Issue(0),&[1]),step(Action::Issue(1),&[2]),
            step(claim(0,&a),&[3,4]),Node::Exit(Exit::Return),
            step(Action::Discharge(0),&[5]),Node::Exit(Exit::Return)];
        let r=analyze(&[a,b],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::OutstandingAtReturn]));
        assert!(!r.complete&&!r.proof_available);
    }
    #[test]
    fn mismatches_and_reissue_do_not_create_false_success(){
        let a=obligation(RecoverableEvent::Throw,'a');
        let b=obligation(RecoverableEvent::Raise,'a');
        let g=[step(Action::Issue(0),&[1,2]),step(claim(0,&b),&[3]),
            step(Action::Issue(0),&[3]),Node::Exit(Exit::Return)];
        let r=analyze(&[a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::Reissued,Finding::ClaimIdentityMismatch]));
    }
    #[test]
    fn explicit_discharge_and_boundary_transfer(){
        let a=obligation(RecoverableEvent::Err,'b');
        let g=[step(Action::Issue(0),&[1,3]),step(claim(0,&a),&[2]),
            step(Action::Discharge(0),&[4]),Node::Exit(Exit::Transfer(0)),Node::Exit(Exit::Return)];
        let open=analyze(&[a.clone()],&g,BoundaryKind::Callable).unwrap();
        assert_eq!(open.findings,BTreeSet::from([Finding::ReturnWithoutLive,Finding::CallableTransferCandidate]));
        let closed=analyze(&[a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(closed.findings,BTreeSet::from([Finding::ReturnWithoutLive,Finding::ClosedTransfer]));
    }
    #[test]
    fn unknown_cycles_and_malformed_unreachable_nodes(){
        let g=[step(Action::Pass,&[0,1]),Node::Exit(Exit::Cancel)];
        let r=analyze(&[],&g,BoundaryKind::Closed).unwrap();
        assert!(r.possible_cycle&&r.findings.contains(&Finding::CancelCleanupUnknown));
        assert!(analyze(&[],&[Node::Exit(Exit::Return),step(Action::Issue(0),&[0])],BoundaryKind::Closed).is_err());
    }
    #[test]
    fn distinct_live_slots_and_shortest_witnesses_are_preserved(){
        let a=obligation(RecoverableEvent::Throw,'a');
        let b=a.clone();
        let g=[step(Action::Pass,&[1,2]),step(Action::Issue(0),&[3,4]),
            step(Action::Issue(1),&[3]),Node::Exit(Exit::Return),
            step(claim(0,&a),&[3])];
        let r=analyze(&[a.clone(),b.clone()],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::OutstandingAtReturn]));
        assert_eq!(r.witnesses.len(),2);
        for w in &r.witnesses{
            let slot=w.slot.unwrap();
            assert_eq!(w.nodes,Some(vec![0,slot+1,3]));
            assert_eq!(w.pending_slots,vec![slot]);
            assert!(w.claimed_slots.is_empty());
            assert_eq!(w.node_count,3);
        }
        let short=analyze_with_witness_budget(&[a,b],&g,BoundaryKind::Closed,2).unwrap();
        assert_eq!(short.findings,r.findings);
        assert_eq!(short.reachable_states,r.reachable_states);
        assert!(short.witnesses.iter().all(|w|w.nodes.is_none()&&w.node_count==3));
    }
    #[test]
    fn failing_action_and_transfer_keep_exact_responsibility(){
        let a=obligation(RecoverableEvent::Raise,'a');
        let g=[step(Action::Issue(0),&[1]),step(Action::Issue(1),&[2]),
            step(claim(0,&a),&[3,4]),Node::Exit(Exit::Transfer(0)),
            step(Action::Discharge(1),&[5]),Node::Exit(Exit::Return)];
        let r=analyze(&[a.clone(),a],&g,BoundaryKind::Closed).unwrap();
        assert_eq!(r.findings,BTreeSet::from([Finding::ClosedTransfer,
            Finding::OtherOutstandingAtTransfer,Finding::DischargeNotClaimed]));
        for w in r.witnesses{
            assert_eq!(w.pending_slots,vec![1]);
            assert_eq!(w.claimed_slots,vec![0]);
            assert_eq!(w.slot,Some(if w.finding==Finding::ClosedTransfer{0}else{1}));
        }
        assert!(analyze_with_witness_budget(&[],&[Node::Exit(Exit::Return)],BoundaryKind::Closed,0).is_err());
    }
    #[test]
    fn all_packed_states_preserve_nonselected_slots(){
        let inventory=vec![obligation(RecoverableEvent::Err,'b');4];
        for bits in 0..256 {for slot in 0..4{
            for action in [Action::Issue(slot),claim(slot,&inventory[slot]),Action::Discharge(slot)]{
                let expected=match (&action,state(bits,slot)){
                    (Action::Issue(_),State::Fresh)=>Some(State::Pending),
                    (Action::Claim{..},State::Pending)=>Some(State::Claimed),
                    (Action::Discharge(_),State::Claimed)=>Some(State::Discharged),
                    _=>None,
                };
                let got=advance(bits,&action,&inventory);
                assert_eq!(got.is_ok(),expected.is_some());
                if let (Ok(next),Some(s))=(got,expected){
                    assert_eq!(state(next,slot),s);
                    for other in 0..4{if other!=slot{assert_eq!(state(next,other),state(bits,other));}}
                }
            }
        }}
    }
}

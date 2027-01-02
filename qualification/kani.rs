// The harness script imports the production function bodies directly.
// Only the error payload changes to a borrowed string to avoid allocations.
type Result<T> = std::result::Result<T, &'static str>;

#[kani::proof]
fn materialization() {
    let (used,cost,cap):(usize,usize,usize) = kani::any();
    let mathematical=used as u128 + cost as u128;
    let result=charge(used,cost,cap);
    assert_eq!(result.is_ok(),mathematical<=cap as u128);
    if let Ok(after)=result { assert_eq!(after as u128,mathematical); }
}

#[kani::proof]
fn version() {
    let base:i64=kani::any();
    kani::assume(base>=0);
    match successor(base) {
        Ok(next)=>assert!(next>base && next as i128 == base as i128+1),
        Err(_)=>assert_eq!(base,i64::MAX),
    }
}

#[kani::proof]
#[kani::unwind(40)]
fn session() {
    let mut state:Session = match kani::any::<u8>() {
        0=>Session::New, 1=>Session::Negotiated, _=>Session::Ready
    };
    let event=kani::any::<u8>();
    let name=match event {
        0=>"initialize",1=>"notifications/initialized",2=>"tools/list",3=>"tools/call",
        4=>"ping",_=>"other"
    };
    let id=kani::any::<bool>();
    let valid=kani::any::<bool>();
    let before=state;
    let decision=state.admit(name,id,valid);
    if state==Session::Ready && before!=Session::Ready {
        assert!(before==Session::Negotiated && !id && event==1);
    }
    if state==Session::Negotiated && before==Session::New {
        assert!(id && valid && event==0);
    }
    if event==2 || event==3 {
        assert_eq!(decision==SessionAction::Dispatch,before==Session::Ready && id);
    }
}

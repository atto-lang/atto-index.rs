//! Concurrency refinement at the cancellation and permit boundaries.
type Result<T> = std::result::Result<T, String>;
use loom::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use loom::thread;
use std::time::Instant;
include!(concat!(env!("OUT_DIR"), "/control.rs"));

#[test]
fn publication_and_permit_release() {
    loom::model(|| {
        let permit = Arc::new(Mutex::new(false));
        let state = Arc::new(Mutex::new((0u8,0u8)));
        let control = QueryControl::new(Instant::now()+std::time::Duration::from_secs(60));
        let request = control.clone();
        let gate = permit.clone();
        let reader = state.clone();
        let read = thread::spawn(move || {
            let mut admitted = gate.lock().unwrap();
            if request.check().is_err() { return; }
            assert!(!*admitted);
            *admitted=true;
            drop(admitted);
            let (version, payload)=*reader.lock().unwrap();
            *gate.lock().unwrap()=false;
            if request.check().is_ok() { assert_eq!(version,payload); }
        });
        let writer = thread::spawn(move || { *state.lock().unwrap()=(1,1); });
        control.cancel();
        read.join().unwrap();
        writer.join().unwrap();
        assert!(!*permit.lock().unwrap());
        assert!(control.check().is_err());
    });
}

#[test]
fn cancellation_is_monotone() {
    loom::model(|| {
        let ctrl=QueryControl::new(Instant::now()+std::time::Duration::from_secs(60));
        let reader=ctrl.clone();
        let t=thread::spawn(move || {
            if reader.stopped() { assert!(reader.check().is_err()); }
            reader
        });
        ctrl.cancel();
        let reader=t.join().unwrap();
        assert!(reader.stopped());
    });
}

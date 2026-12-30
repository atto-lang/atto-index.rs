//! Pilot, separate host SQLite proof receipt inventory. Caller supplies claim
//! scope and independent current identities. No solver or producer attestation.
use crate::{err, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

pub type InputInventory = BTreeMap<String, String>;
const MAX_INPUTS: usize = 128;
const MAX_DEPENDENTS: usize = 1024;
const DDL: &str = include_str!("../schema/proof_receipts_v1.sql");
const IMPACT: &str = include_str!("../schema/proof_impact_v1.sql");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptStatus {
    pub outcome: String,
    pub freshness: &'static str,
    pub certified: bool,
    pub changed: Vec<String>,
    pub missing: Vec<String>,
    pub added: Vec<String>,
}

fn hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn name(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|b|
        b.is_ascii_alphanumeric() || b"_.:/-#".contains(&b))
}
fn inventory(inputs: &InputInventory, allow_empty: bool) -> Result<()> {
    if (!allow_empty && inputs.is_empty()) || inputs.len() > MAX_INPUTS ||
        inputs.iter().any(|(k,v)| !name(k,256) || !hex(v)) {
        return Err("invalid proof input inventory".into());
    }
    Ok(())
}
fn identity(claim: &str, outcome: &str, inputs: &InputInventory) -> Result<String> {
    if !name(claim,512) || !matches!(outcome,"UNSAT"|"SAT"|"UNKNOWN"|"NOT_EXECUTED") {
        return Err("invalid proof claim or outcome".into());
    }
    inventory(inputs,false)?;
    let rows: Vec<_> = inputs.iter().collect();
    let bytes = serde_json::to_vec(&("atto-proof-receipt-v1",claim,outcome,rows)).map_err(err)?;
    Ok(format!("{:x}",Sha256::digest(bytes)))
}

pub struct ProofReceiptStore {
    conn: Connection,
}
impl ProofReceiptStore {
    /// Use a separately selected host database, not the static index file.
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path).map_err(err)?)
    }
    pub fn open_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory().map_err(err)?)
    }
    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;").map_err(err)?;
        let tx = Transaction::new_unchecked(&conn,TransactionBehavior::Immediate).map_err(err)?;
        tx.execute_batch(DDL).map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(Self {conn})
    }
    /// Append one complete receipt atomically. Identical duplicate insertions
    /// return an error rather than modifying history or replacing input rows.
    pub fn record(&self, claim: &str, outcome: &str, inputs: &InputInventory) -> Result<String> {
        let id = identity(claim,outcome,inputs)?;
        let tx = Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(err)?;
        // A reserved receipt:<claim> input references an already stored exact
        // historical receipt, not whatever happens to be newest for that claim.
        for (k,v) in inputs {
            if let Some(target)=k.strip_prefix("receipt:") {
                if !name(target,248) {return Err("invalid referenced claim".into());}
                let found: bool=tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM proof_receipts_v1 WHERE id=?1 AND claim=?2)",
                    params![v,target], |r|r.get(0)).map_err(err)?;
                if !found {return Err("unknown referenced proof receipt".into());}
            }
        }
        tx.execute("INSERT INTO proof_receipts_v1(id,claim,outcome) VALUES (?1,?2,?3)",params![&id,claim,outcome]).map_err(err)?;
        for (k,v) in inputs {
            tx.execute("INSERT INTO proof_receipt_inputs_v1(receipt_id,name,digest) VALUES (?1,?2,?3)",params![&id,k,v]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(id)
    }
    /// Compare with a caller-supplied claim-scoped current input inventory.
    /// Always return uncertified, even when an UNSAT receipt matches.
    pub fn inspect(&self, id: &str, claim: &str, current: &InputInventory) -> Result<ReceiptStatus> {
        if !hex(id) || !name(claim,512) {return Err("invalid receipt identity".into());}
        inventory(current,true)?;
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        let header: Option<(String,String)> = tx.query_row(
            "SELECT claim,outcome FROM proof_receipts_v1 WHERE id=?1",[id],
            |r| Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
        let Some((stored_claim,outcome)) = header else {
            return Ok(ReceiptStatus {outcome:"UNKNOWN".into(),freshness:"INCOMPLETE",
                certified:false,changed:vec![],missing:vec![],added:vec![]});
        };
        if stored_claim != claim {return Err("receipt claim mismatch".into());}
        let prior: InputInventory = {
            let mut st = tx.prepare("SELECT name,digest FROM proof_receipt_inputs_v1 WHERE receipt_id=?1 ORDER BY name LIMIT 129").map_err(err)?;
            let rows = st.query_map([id],|r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).map_err(err)?;
            rows.collect::<rusqlite::Result<_>>().map_err(err)?
        };
        if identity(&stored_claim,&outcome,&prior)? != id {return Err("receipt content mismatch".into());}
        let changed: Vec<_> = prior.iter().filter(|(k,v)| current.get(*k).is_some_and(|c|c!=*v)).map(|(k,_)|k.clone()).collect();
        let missing: Vec<_> = prior.keys().filter(|k|!current.contains_key(*k)).cloned().collect();
        let added: Vec<_> = current.keys().filter(|k|!prior.contains_key(*k)).cloned().collect();
        let freshness = if !changed.is_empty() || !added.is_empty() {"STALE"}
            else if !missing.is_empty() {"INCOMPLETE"} else {"MATCHED_INPUTS"};
        tx.commit().map_err(err)?;
        Ok(ReceiptStatus {outcome,freshness,certified:false,changed,missing,added})
    }
    /// Bounded reverse lookup of historical candidate receipts, not a proof
    /// that the input inventory is complete. No silent truncation.
    pub fn dependents(&self, claim: &str, input: &str) -> Result<Vec<String>> {
        if !name(claim,512) || !name(input,256) {return Err("invalid proof lookup".into());}
        let mut st = self.conn.prepare("SELECT r.id FROM proof_receipts_v1 r JOIN proof_receipt_inputs_v1 i ON r.id=i.receipt_id WHERE r.claim=?1 AND i.name=?2 ORDER BY r.id LIMIT 1025").map_err(err)?;
        let rows = st.query_map(params![claim,input],|r|r.get::<_,String>(0)).map_err(err)?;
        let ids = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        if ids.len()>MAX_DEPENDENTS {return Err("proof dependent result budget exceeded".into());}
        Ok(ids)
    }
    /// Conservative historical impact of an ordinary input identity across
    /// claims and explicitly bound receipt edges. A result is a candidate set,
    /// not a freshness or authenticity verdict. No implicit dependency edges.
    pub fn impact(&self, input: &str) -> Result<Vec<String>> {
        if !name(input,256) || input.starts_with("receipt:") {
            return Err("invalid ordinary proof input".into());
        }
        let mut st=self.conn.prepare(IMPACT).map_err(err)?;
        let rows=st.query_map([input],|r|r.get::<_,String>(0)).map_err(err)?;
        let ids=rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        if ids.len()>MAX_DEPENDENTS {return Err("proof impact result budget exceeded".into());}
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn inputs() -> InputInventory {
        BTreeMap::from([("source".into(),"a".repeat(64)),("solver".into(),"b".repeat(64))])
    }
    #[test]
    fn freshness_outcome_and_scope_are_separate() {
        let db=ProofReceiptStore::open_memory().unwrap();
        let base=inputs();
        for outcome in ["UNSAT","SAT","UNKNOWN","NOT_EXECUTED"] {
            let id=db.record("f/0",outcome,&base).unwrap();
            let status=db.inspect(&id,"f/0",&base).unwrap();
            assert_eq!(status.outcome,outcome);
            assert_eq!(status.freshness,"MATCHED_INPUTS");
            assert!(!status.certified);
            let mut now=base.clone();now.remove("solver");
            assert_eq!(db.inspect(&id,"f/0",&now).unwrap().freshness,"INCOMPLETE");
            now.insert("source".into(),"c".repeat(64));
            let s=db.inspect(&id,"f/0",&now).unwrap();
            assert_eq!(s.freshness,"STALE");assert_eq!(s.changed,vec!["source"]);assert_eq!(s.missing,vec!["solver"]);
            let mut extra=base.clone();extra.insert("cfg".into(),"d".repeat(64));
            assert_eq!(db.inspect(&id,"f/0",&extra).unwrap().added,vec!["cfg"]);
            assert!(db.inspect(&id,"g/0",&base).is_err());
            assert!(db.record("f/0",outcome,&base).is_err());
        }
        assert_eq!(db.dependents("f/0","source").unwrap().len(),4);
        assert!(db.dependents("g/0","source").unwrap().is_empty());
        assert!(db.record("f/0","PROVEN",&base).is_err());
        assert!(db.record("f/0","UNSAT",&InputInventory::new()).is_err());
        assert_eq!(db.inspect(&"0".repeat(64),"f/0",&base).unwrap().freshness,"INCOMPLETE");
    }
    #[test]
    fn impact_follows_exact_receipt_versions_across_claims() {
        let db=ProofReceiptStore::open_memory().unwrap();
        let root=db.record("a","UNSAT",&BTreeMap::from([("source:a".into(),"a".repeat(64))])).unwrap();
        let other=db.record("a","SAT",&BTreeMap::from([("source:b".into(),"b".repeat(64))])).unwrap();
        let mid=db.record("b","UNSAT",&BTreeMap::from([("receipt:a".into(),root.clone())])).unwrap();
        let leaf=db.record("c","UNKNOWN",&BTreeMap::from([("receipt:b".into(),mid.clone())])).unwrap();
        let _different=db.record("d","UNSAT",&BTreeMap::from([("receipt:a".into(),other.clone())])).unwrap();
        let _ordinary=db.record("e","UNKNOWN",&BTreeMap::from([("ordinary".into(),root.clone())])).unwrap();
        let mut expected=vec![root.clone(),mid,leaf];expected.sort();
        assert_eq!(db.impact("source:a").unwrap(),expected);
        assert!(db.impact("receipt:a").is_err());
        assert!(db.record("wrong","UNSAT",&BTreeMap::from([("receipt:b".into(),root)])).is_err());
        assert!(db.record("missing","UNKNOWN",&BTreeMap::from([("receipt:a".into(),"0".repeat(64))])).is_err());
    }
    #[test]
    fn impact_budget_is_not_silent_truncation() {
        let db=ProofReceiptStore::open_memory().unwrap();
        for i in 0..1024 {
            db.record(&format!("claim:{i}"),"UNKNOWN",&inputs()).unwrap();
        }
        assert_eq!(db.impact("source").unwrap().len(),1024);
        db.record("claim:1024","UNKNOWN",&inputs()).unwrap();
        assert!(db.impact("source").is_err());
    }
    #[test]
    fn rollback_and_content_validation() {
        let db=ProofReceiptStore::open_memory().unwrap();
        let base=inputs();
        db.conn.execute_batch("CREATE TRIGGER reject_solver BEFORE INSERT ON proof_receipt_inputs_v1 WHEN NEW.name='solver' BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        assert!(db.record("f/0","UNSAT",&base).is_err());
        assert_eq!(db.conn.query_row("SELECT count(*) FROM proof_receipts_v1",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        db.conn.execute_batch("DROP TRIGGER reject_solver;").unwrap();
        let id=db.record("f/0","UNSAT",&base).unwrap();
        db.conn.execute("UPDATE proof_receipt_inputs_v1 SET digest=?1 WHERE receipt_id=?2 AND name='source'",params!["e".repeat(64),&id]).unwrap();
        assert!(db.inspect(&id,"f/0",&base).is_err());
    }
}

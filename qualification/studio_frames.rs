//! Studio protocol roundtrip corpus.
use atto_studio_mcp::jsonrpc::{parse_inbound,parse_notification_frame,parse_request_frame};

#[test]
fn seeded_json_roundtrips() {
    let mut x = std::env::var("ATTO_SEED").unwrap().parse::<u64>().unwrap();
    for n in 0..4096 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        let key = format!("key{x}");
        let message = format!(r#"{{"jsonrpc":"2.0","id":{n},"method":"ping","params":{{"{key}":["λ",true,{x}]}}}}"#);
        assert!(parse_request_frame(&message).is_ok(),"{n}");
        let escaped = message.replace(&key,&format!(r#"\u006bey{x}"#));
        assert!(parse_request_frame(&escaped).is_ok());
        let duplicate = message.replace(&key,&format!(r#"{key}":0,"\u006bey{x}"#));
        assert!(parse_request_frame(&duplicate).is_err());
        assert!(parse_inbound(&duplicate).is_err());
        let notification = duplicate.replace(&format!(r#""id":{n},"#),"");
        assert!(parse_notification_frame(&notification).is_err());
        let good = format!(r#"{{"jsonrpc":"2.0","id":{n},"result":{{"count":{x}}}}}"#);
        assert!(parse_inbound(&good).is_ok());
    }
    println!("ATTO_STUDIO {}",serde_json::json!({"cases":4096}));
}

//! Small read-only AQL preview. Dataset names are typed services, never SQL.
use serde_json::{Map, Value};
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub dataset: String,
    pub args: Map<String, Value>,
}
fn tokens(input: &str) -> Result<Vec<&str>, String> {
    if input.len() > 8192 {
        return Err("query exceeds 8 KiB".into());
    }
    let b = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if b[i] == b'"' {
            i += 1;
            let mut closed = false;
            while i < b.len() {
                match b[i] {
                    b'\\' => {
                        i += 1;
                        if i == b.len() {
                            break;
                        }
                        i += 1;
                    }
                    b'"' => {
                        i += 1;
                        closed = true;
                        break;
                    }
                    _ => i += 1,
                }
            }
            if !closed || (i < b.len() && !b[i].is_ascii_whitespace()) {
                return Err("invalid string token".into());
            }
        } else {
            while i < b.len() && !b[i].is_ascii_whitespace() {
                i += 1;
            }
        }
        out.push(&input[start..i]);
        if out.len() > 64 {
            return Err("too many tokens".into());
        }
    }
    Ok(out)
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
}
pub fn parse(input: &str) -> Result<Plan, String> {
    let t = tokens(input)?;
    let mut i = 0;
    fn take<'a>(t: &[&'a str], i: &mut usize) -> Result<&'a str, String> {
        let v = t.get(*i).copied().ok_or("unexpected end of query")?;
        *i += 1;
        Ok(v)
    }
    if take(&t, &mut i)? != "FROM" {
        return Err("expected FROM".into());
    }
    let dataset = take(&t, &mut i)?;
    if !identifier(dataset) || !dataset.contains('.') {
        return Err("invalid dataset".into());
    }
    let mut args = Map::new();
    if t.get(i) == Some(&"WHERE") {
        i += 1;
        loop {
            let key = take(&t, &mut i)?;
            if !identifier(key) || key.contains('.') || key == "limit" {
                return Err("invalid argument".into());
            }
            if take(&t, &mut i)? != "eq" {
                return Err("expected eq".into());
            }
            let v: Value =
                serde_json::from_str(take(&t, &mut i)?).map_err(|_| "invalid literal")?;
            if !(v.is_string() || v.is_i64() || v.is_boolean()) {
                return Err("unsupported literal".into());
            }
            if args.insert(key.into(), v).is_some() {
                return Err("duplicate argument".into());
            }
            if t.get(i) != Some(&"AND") {
                break;
            }
            i += 1;
        }
    }
    if t.get(i) == Some(&"LIMIT") {
        i += 1;
        let raw = take(&t, &mut i)?;
        if !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err("invalid LIMIT".into());
        }
        let n = raw.parse::<u64>().map_err(|_| "invalid LIMIT")?;
        if !(1..=100).contains(&n) {
            return Err("LIMIT must be 1..100".into());
        }
        args.insert("limit".into(), Value::from(n));
    }
    if i != t.len() {
        return Err("unsupported trailing syntax".into());
    }
    Ok(Plan {
        dataset: dataset.into(),
        args,
    })
}
pub fn validate(
    p: &Plan,
    required: &[(&str, &str)],
    optional: &[(&str, &str)],
) -> Result<(), String> {
    for (k, _) in required {
        if !p.args.contains_key(*k) {
            return Err(format!("missing {k}"));
        }
    }
    for (k, v) in &p.args {
        let ty = required
            .iter()
            .chain(optional.iter())
            .find(|(key, _)| *key == k.as_str())
            .map(|(_, t)| *t)
            .ok_or_else(|| format!("unsupported argument {k}"))?;
        let good = match ty {
            "string" => v.as_str().is_some_and(|s| {
                !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
            }),
            "cursor" => v
                .as_str()
                .is_some_and(|s| s.len() <= 512 && !s.chars().any(char::is_control)),
            "integer" => v.as_i64().is_some_and(|n| n >= -1),
            "depth" => v.as_u64().is_some_and(|n| (1..=8).contains(&n)),
            "digest" => v.as_str().is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            }),
            "limit" => v.as_u64().is_some_and(|n| (1..=100).contains(&n)),
            _ => false,
        };
        if !good {
            return Err(format!("invalid {k}"));
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_args() {
        let p = parse(
            r#"FROM coverage.tests WHERE map_id eq "abc" AND semantic_id eq "a b\"c" LIMIT 20"#,
        )
        .unwrap();
        assert_eq!(p.args["semantic_id"], "a b\"c");
        assert!(validate(
            &p,
            &[("map_id", "string"), ("semantic_id", "string")],
            &[("limit", "limit")]
        )
        .is_ok());
    }
    #[test]
    fn invalid_queries() {
        for q in [
            "SELECT * FROM x",
            "FROM a.b;",
            "FROM a.b WHERE x eq 1 AND x eq 2",
            "FROM a.b LIMIT 0",
            "FROM a.b LIMIT 101",
            "FROM a.b LIMIT +1",
            "FROM a.b WHERE x eq {}",
            "FROM a.b WHERE x eq \"x\"DROP",
            "FROM a.b WHERE x eq \"unterminated",
            "FROM a.b LIMIT 1 extra",
        ] {
            assert!(parse(q).is_err(), "{q}");
        }
    }
}

//! Bounded, loopback-only HTTP/1.1 for the local console. No HTTP MCP endpoint.
//! This file decides who may ask; `atto_index::console` decides what is answered.
use atto_index::{agents::random_hex, console};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    time::{Duration, Instant},
};
const HEADER: usize = 8192;
const BODY: usize = 16384;
const RESPONSE: usize = 262144;
/// Browsers open several connections at once and keep some of them silent.
const CONNECTIONS: usize = 32;
const PAGES: [&str; 4] = ["/", "/app.js", "/style.css", "/icon.svg"];
struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn remaining(end: Instant) -> io::Result<Duration> {
    end.checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| invalid("deadline exceeded"))
}
fn read_chunk(s: &mut TcpStream, end: Instant, b: &mut [u8]) -> io::Result<usize> {
    s.set_read_timeout(Some(remaining(end)?))?;
    s.read(b)
}
fn parse_head(b: &[u8]) -> io::Result<(String, String, BTreeMap<String, String>, usize)> {
    if b.len() > HEADER
        || !b
            .iter()
            .all(|&c| matches!(c, b'\r' | b'\n' | b'\t' | 32..=126))
    {
        return Err(invalid("invalid header"));
    }
    let text = std::str::from_utf8(b).map_err(|_| invalid("invalid header"))?;
    let mut lines = text
        .strip_suffix("\r\n\r\n")
        .ok_or_else(|| invalid("invalid framing"))?
        .split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("");
    let path = first.next().unwrap_or("");
    if !matches!(method, "GET" | "POST")
        || !(PAGES.contains(&path) || console::ENDPOINTS.contains(&path))
        || first.next() != Some("HTTP/1.1")
        || first.next().is_some()
    {
        return Err(invalid("unsupported request line"));
    }
    let mut headers = BTreeMap::new();
    for line in lines {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| invalid("invalid header line"))?;
        if k.is_empty()
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || v.bytes().any(|b| b < 32 && b != b'\t')
        {
            return Err(invalid("invalid header field"));
        }
        if headers
            .insert(k.to_ascii_lowercase(), v.trim().to_owned())
            .is_some()
        {
            return Err(invalid("duplicate header"));
        }
    }
    if ["transfer-encoding", "expect", "upgrade"]
        .iter()
        .any(|k| headers.contains_key(*k))
    {
        return Err(invalid("unsupported framing"));
    }
    let n = match headers.get("content-length") {
        None if method == "GET" => 0,
        Some(v) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => {
            v.parse::<usize>().map_err(|_| invalid("invalid length"))?
        }
        _ => return Err(invalid("length required")),
    };
    if n > BODY || (method == "GET" && n != 0) {
        return Err(invalid("invalid body size"));
    }
    Ok((method.into(), path.into(), headers, n))
}
fn request(s: &mut TcpStream) -> io::Result<Request> {
    let end = Instant::now() + Duration::from_secs(3);
    let mut data = Vec::new();
    let mut buf = [0; 1024];
    let head = loop {
        if let Some(i) = data.windows(4).position(|x| x == b"\r\n\r\n") {
            break i + 4;
        }
        if data.len() >= HEADER {
            return Err(invalid("header budget"));
        }
        let cap = (HEADER - data.len()).min(buf.len());
        let n = read_chunk(s, end, &mut buf[..cap])?;
        if n == 0 {
            return Err(invalid("truncated header"));
        }
        data.extend_from_slice(&buf[..n]);
    };
    let (method, path, headers, n) = parse_head(&data[..head])?;
    if data.len() - head > n {
        return Err(invalid("trailing bytes"));
    }
    while data.len() - head < n {
        let cap = (n - (data.len() - head)).min(buf.len());
        let k = read_chunk(s, end, &mut buf[..cap])?;
        if k == 0 {
            return Err(invalid("truncated body"));
        }
        data.extend_from_slice(&buf[..k]);
    }
    Ok(Request {
        method,
        path,
        headers,
        body: data.split_off(head),
    })
}
fn token_valid(s: &str) -> bool {
    (32..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn equal(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut d = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        d |= x ^ y;
    }
    d == 0
}
fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}
fn index_html(title: &str) -> String {
    include_str!("web/index.html").replace("ATTO_TITLE", &escape_html(title))
}
fn host(r: &Request, port: u16) -> bool {
    r.headers
        .get("host")
        .is_some_and(|h| h == &format!("127.0.0.1:{port}") || h == &format!("localhost:{port}"))
}
fn authorized(r: &Request, port: u16, token: &str) -> bool {
    host(r, port)
        && r.headers
            .get("origin")
            .is_some_and(|o| o == &format!("http://{}", r.headers["host"]))
        && r.headers
            .get("authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|v| equal(v, token))
        && r.headers
            .get("content-type")
            .is_some_and(|v| v == "application/json")
        && r.headers
            .get("sec-fetch-site")
            .is_none_or(|v| v == "same-origin")
}
fn send(s: &mut TcpStream, status: &str, ty: &str, body: &[u8]) -> io::Result<()> {
    let head=format!("HTTP/1.1 {status}\r\nContent-Type: {ty}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nPermissions-Policy: camera=(), microphone=(), geolocation=()\r\nCross-Origin-Resource-Policy: same-origin\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\n\r\n",body.len());
    let end = Instant::now() + Duration::from_secs(3);
    for mut bytes in [head.as_bytes(), body] {
        while !bytes.is_empty() {
            s.set_write_timeout(Some(remaining(end)?))?;
            let n = s.write(bytes)?;
            if n == 0 {
                return Err(invalid("closed socket"));
            }
            bytes = &bytes[n..];
        }
    }
    Ok(())
}
struct Capped(Vec<u8>);
impl Write for Capped {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if b.len() > RESPONSE - self.0.len() {
            return Err(invalid("response budget"));
        }
        self.0.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn reply(s: &mut TcpStream, status: &str, v: Value) -> io::Result<()> {
    let mut out = Capped(Vec::new());
    if serde_json::to_writer(&mut out, &v).is_err() {
        return send(
            s,
            "413 Content Too Large",
            "application/json",
            br#"{"error":"response exceeds budget"}"#,
        );
    }
    send(s, status, "application/json", &out.0)
}
fn status_line(status: u16) -> &'static str {
    match status {
        200 => "200 OK",
        202 => "202 Accepted",
        400 => "400 Bad Request",
        403 => "403 Forbidden",
        404 => "404 Not Found",
        409 => "409 Conflict",
        _ => "503 Service Unavailable",
    }
}
/// The operator's token, or a new one that lives as long as this process.
fn session_token() -> Result<String, String> {
    match std::env::var("ATTO_WEB_TOKEN") {
        Ok(token) if token_valid(&token) => Ok(token),
        Ok(_) => Err("ATTO_WEB_TOKEN must be 32 to 128 letters, digits, - or _".into()),
        Err(std::env::VarError::NotPresent) => random_hex(32)
            .map_err(|e| format!("{e}; set ATTO_WEB_TOKEN to a random base64url token")),
        Err(e) => Err(format!("invalid ATTO_WEB_TOKEN: {e}")),
    }
}
fn handle(
    s: &mut TcpStream,
    port: u16,
    token: &str,
    title: &str,
    answer: &impl Fn(&str, &Value) -> (u16, Value),
) -> io::Result<()> {
    let r = match request(s) {
        Ok(r) => r,
        Err(_) => return send(s, "400 Bad Request", "text/plain", b"invalid request"),
    };
    if !host(&r, port) {
        return send(s, "403 Forbidden", "text/plain", b"invalid host");
    }
    match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/") => send(
            s,
            "200 OK",
            "text/html; charset=utf-8",
            index_html(title).as_bytes(),
        ),
        ("GET", "/app.js") => send(
            s,
            "200 OK",
            "text/javascript; charset=utf-8",
            include_bytes!("web/app.js"),
        ),
        ("GET", "/style.css") => send(
            s,
            "200 OK",
            "text/css; charset=utf-8",
            include_bytes!("web/style.css"),
        ),
        ("GET", "/icon.svg") => send(s, "200 OK", "image/svg+xml", include_bytes!("web/icon.svg")),
        ("POST", path) if console::ENDPOINTS.contains(&path) => {
            if !authorized(&r, port, token) {
                return send(s, "403 Forbidden", "text/plain", b"unauthorized");
            }
            // A single JSON string or null avoids duplicate JSON object keys.
            let v: Value = match serde_json::from_slice(&r.body) {
                Ok(v) => v,
                Err(_) => return reply(s, "400 Bad Request", json!({"error":"invalid JSON"})),
            };
            let (status, data) = answer(path, &v);
            reply(s, status_line(status), data)
        }
        _ => send(s, "404 Not Found", "text/plain", b"not found"),
    }
}
pub fn serve(port: u16, title: &str, console: console::Console) -> Result<(), String> {
    let token = session_token()?;
    let listener =
        TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    // The fragment stays in the browser: it is never part of a request.
    // Not `eprintln!`, which panics when nobody reads the other end.
    let _ = writeln!(
        io::stderr(),
        "{title}: http://127.0.0.1:{port}/#token={token}\nOpen that link. Anyone who has it can use this console until you stop it."
    );
    let shared = Arc::new((token, title.to_owned(), console));
    for stream in listener.incoming() {
        let Ok(mut s) = stream else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        // Each running connection holds one reference.
        if Arc::strong_count(&shared) > CONNECTIONS {
            continue;
        }
        let shared = shared.clone();
        let _ = std::thread::Builder::new().spawn(move || {
            let (token, title, console) = &*shared;
            let _ = handle(&mut s, port, token, title, &|path, body| {
                console.handle(path, body)
            });
        });
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framing() {
        assert!(parse_head(
            b"POST /api/query HTTP/1.1\r\nHost: localhost:7401\r\nContent-Length: 2\r\n\r\n"
        )
        .is_ok());
        for b in [
            "GET / HTTP/1.1\r\nHost: a\r\nhost: b\r\n\r\n",
            "POST /api/query HTTP/1.1\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n",
            "POST /api/query HTTP/1.1\r\nContent-Length: 999999\r\n\r\n",
            "GET /?x HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.1\r\nUpgrade: websocket\r\n\r\n",
        ] {
            assert!(parse_head(b.as_bytes()).is_err());
        }
    }
    #[test]
    fn bounded_output() {
        let mut w = Capped(Vec::new());
        assert!(w.write_all(&vec![0; RESPONSE]).is_ok());
        assert!(w.write_all(&[0]).is_err());
    }
    #[test]
    fn comparison_is_length_and_content_exact() {
        assert!(equal("", ""));
        assert!(!equal("a", ""));
        assert!(!equal("", "a"));
        assert!(equal("same-token", "same-token"));
        assert!(!equal("same-token", "same-tokeN"));
        assert!(!equal("prefix", "prefix-extra"));
    }
    #[test]
    fn title_is_html_escaped_in_index() {
        let html = index_html(r#"<script>alert("x")</script>&'"#);
        assert!(!html.contains("<script>alert"));
        assert!(html.contains("&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;&amp;&#39;"));
        assert!(index_html("AttoIndex").contains("AttoIndex"));
    }
    #[test]
    fn auth_matrix() {
        let token = "x".repeat(40);
        for h in [false, true] {
            for o in [false, true] {
                for a in [false, true] {
                    for c in [false, true] {
                        for f in [false, true] {
                            let headers = BTreeMap::from([
                                (
                                    "host".into(),
                                    if h {
                                        "localhost:7401"
                                    } else {
                                        "evil.test:7401"
                                    }
                                    .into(),
                                ),
                                (
                                    "origin".into(),
                                    if o {
                                        "http://localhost:7401"
                                    } else {
                                        "http://evil.test"
                                    }
                                    .into(),
                                ),
                                (
                                    "authorization".into(),
                                    format!("Bearer {}", if a { token.as_str() } else { "wrong" }),
                                ),
                                (
                                    "content-type".into(),
                                    if c { "application/json" } else { "text/plain" }.into(),
                                ),
                                (
                                    "sec-fetch-site".into(),
                                    if f { "same-origin" } else { "cross-site" }.into(),
                                ),
                            ]);
                            let r = Request {
                                method: "POST".into(),
                                path: "/api/query".into(),
                                headers,
                                body: vec![],
                            };
                            assert_eq!(authorized(&r, 7401, &token), h && o && a && c && f);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod socket_tests {
    use super::*;
    use std::net::Shutdown;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[test]
    fn actual_loopback_socket_enforces_dispatch_boundary() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = "x".repeat(40);
        let worker_token = token.clone();
        let worker = std::thread::spawn(move || {
            let calls = AtomicUsize::new(0);
            for _ in 0..4 {
                let (mut socket, _) = listener.accept().unwrap();
                handle(&mut socket, port, &worker_token, "Atto", &|path, body| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    assert_eq!(path, "/api/query");
                    match body.as_str() {
                        Some("FROM coverage.maps") => (200, json!({"data":[{"ok":true}]})),
                        _ => (400, json!({"error":"unexpected"})),
                    }
                })
                .unwrap();
            }
            assert_eq!(calls.load(Ordering::Relaxed), 2);
        });
        let exchange = |origin: &str, bearer: &str, body: &str| {
            let mut s = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            write!(s,"POST /api/query HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
            s.shutdown(Shutdown::Write).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        let origin = format!("http://127.0.0.1:{port}");
        assert!(
            exchange("http://evil.test", &token, r#""FROM coverage.maps""#)
                .starts_with("HTTP/1.1 403")
        );
        assert!(exchange(&origin, "wrong", r#""FROM coverage.maps""#).starts_with("HTTP/1.1 403"));
        assert!(
            exchange(&origin, &token, r#"{"query":"FROM coverage.maps"}"#)
                .starts_with("HTTP/1.1 400")
        );
        let out = exchange(&origin, &token, r#""FROM coverage.maps""#);
        assert!(out.starts_with("HTTP/1.1 200"));
        assert!(out.contains(r#"{"data":[{"ok":true}]}"#));
        assert!(out.contains("X-Frame-Options: DENY"));
        assert!(out.contains("Permissions-Policy: camera=()"));
        worker.join().unwrap();
    }
    #[test]
    fn index_page_escapes_untrusted_title() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            handle(&mut socket, port, "x", "<b>t</b>", &|_, _| (200, json!({}))).unwrap();
        });
        let mut s = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(s, "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").unwrap();
        s.shutdown(Shutdown::Write).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200"));
        assert!(out.contains("&lt;b&gt;t&lt;/b&gt;"));
        assert!(!out.contains("<b>t</b>"));
        worker.join().unwrap();
    }
}

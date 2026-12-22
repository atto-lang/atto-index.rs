//! Experimental loopback-only browser transport, not MCP Streamable HTTP.
#![forbid(unsafe_code)]
use axum::{
    body::Body, extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next}, response::{IntoResponse, Response},
    routing::{get, post}, Json, Router,
};
use serde::Deserialize;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;

type QueryFn = dyn Fn(&str) -> Result<Value, String> + Send + Sync;
struct App {
    host: String,
    origin: String,
    bearer: String,
    schema: Value,
    query: Box<QueryFn>,
    slots: Arc<Semaphore>,
}
const MAX_RESPONSE: usize = 256 * 1024;
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query { query: String }

fn one(h: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    let all = h.get_all(name);
    let mut it = all.iter();
    let v = it.next()?.to_str().ok()?;
    if it.next().is_some() { return None; }
    Some(v)
}
fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}
fn authorize(a: &App, req: &Request) -> Result<(), StatusCode> {
    let h = req.headers();
    if one(h, header::HOST) != Some(a.host.as_str()) || req.uri().query().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if h.contains_key(header::ORIGIN) && one(h, header::ORIGIN) != Some(a.origin.as_str()) {
        return Err(StatusCode::FORBIDDEN);
    }
    if req.uri().path().starts_with("/api/") {
        if req.method() == Method::POST && one(h, header::ORIGIN) != Some(a.origin.as_str()) {
            return Err(StatusCode::FORBIDDEN);
        }
        if !one(h, header::AUTHORIZATION).is_some_and(|x| same_secret(x,&a.bearer)) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if req.method() == Method::POST && one(h, header::CONTENT_TYPE) != Some("application/json") {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
    }
    Ok(())
}
async fn guard(State(a): State<Arc<App>>, req: Request, next: Next) -> Response {
    let mut r = match authorize(&a,&req) {
        Ok(()) => next.run(req).await,
        Err(e) => e.into_response(),
    };
    let h = r.headers_mut();
    for (k,v) in [
        ("content-security-policy",CSP), ("cache-control","no-store"),
        ("x-content-type-options","nosniff"), ("referrer-policy","no-referrer"),
        ("x-frame-options","DENY"), ("cross-origin-resource-policy","same-origin"),
    ] { h.insert(header::HeaderName::from_static(k), HeaderValue::from_static(v)); }
    r
}
fn asset(mime: &'static str, bytes: &'static str) -> Response {
    ([(header::CONTENT_TYPE,mime)],bytes).into_response()
}
async fn index() -> Response { asset("text/html; charset=utf-8",include_str!("../assets/index.html")) }
async fn script() -> Response { asset("text/javascript; charset=utf-8",include_str!("../assets/app.js")) }
async fn style() -> Response { asset("text/css; charset=utf-8",include_str!("../assets/style.css")) }
async fn schema(State(a): State<Arc<App>>) -> Json<Value> { Json(a.schema.clone()) }
async fn query(State(a): State<Arc<App>>, Json(q): Json<Query>) -> Response {
    if q.query.len() > 8192 { return StatusCode::PAYLOAD_TOO_LARGE.into_response(); }
    let permit = match a.slots.clone().try_acquire_owned() {
        Ok(p) => p, Err(_) => return StatusCode::TOO_MANY_REQUESTS.into_response(),
    };
    // Keep the permit inside the worker even when the HTTP wait times out.
    // This is a response deadline, NOT cancellation or a SQLite work bound.
    let task = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let value = (a.query)(&q.query)?;
        serde_json::to_vec(&value).map_err(|e| e.to_string())
    });
    match tokio::time::timeout(Duration::from_secs(10),task).await {
        Ok(Ok(Ok(data))) if data.len() <= MAX_RESPONSE =>
            ([(header::CONTENT_TYPE,"application/json")],Body::from(data)).into_response(),
        Ok(Ok(Ok(_))) => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Ok(Ok(Err(_))) => StatusCode::BAD_REQUEST.into_response(),
        Ok(Err(_)) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(_) => StatusCode::GATEWAY_TIMEOUT.into_response(),
    }
}

pub async fn serve(port: u16, schema_value: Value, query_fn: impl Fn(&str)->Result<Value,String> + Send + Sync + 'static) -> Result<(),String> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1",port)).await.map_err(|e|e.to_string())?;
    let host = listener.local_addr().map_err(|e|e.to_string())?.to_string();
    let origin = format!("http://{host}");
    let mut random = [0u8;32];
    getrandom::getrandom(&mut random).map_err(|e|e.to_string())?;
    let secret: String = random.iter().map(|b|format!("{b:02x}")).collect();
    let a = Arc::new(App{host, origin:origin.clone(), bearer:format!("Bearer {secret}"),
        schema:schema_value,query:Box::new(query_fn),slots:Arc::new(Semaphore::new(1))});
    let app = Router::new().route("/",get(index)).route("/app.js",get(script))
        .route("/style.css",get(style)).route("/api/v1/schema",get(schema))
        .route("/api/v1/query",post(query))
        .layer(DefaultBodyLimit::max(16*1024))
        .with_state(a.clone()).layer(middleware::from_fn_with_state(a,guard));
    // Token only on local operator terminal; never in an HTTP query or access log.
    eprintln!("Open {origin}/ and paste session token: {secret}");
    axum::serve(listener,app).await.map_err(|e|e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finite_admission_matrix() {
        let a=App{host:"127.0.0.1:7420".into(),origin:"http://127.0.0.1:7420".into(),
            bearer:"Bearer session".into(),schema:Value::Null,
            query:Box::new(|_|Ok(Value::Null)),slots:Arc::new(Semaphore::new(1))};
        for host in [None,Some("127.0.0.1:7420"),Some("other")] {
            for origin in [None,Some("http://127.0.0.1:7420"),Some("null"),Some("http://other")] {
                for auth in [None,Some("Bearer session"),Some("Bearer other")] {
                    for mime in [None,Some("application/json"),Some("text/plain")] {
                        for method in [Method::GET,Method::POST] {
                            for path in ["/","/api/v1/schema","/api/v1/query"] {
                                for extra in [false,true] {
                                    let uri=if extra {format!("{path}?x=1")}else{path.into()};
                                    let mut b=axum::http::Request::builder().method(method.clone()).uri(uri);
                                    for (k,v) in [("host",host),("origin",origin),("authorization",auth),("content-type",mime)] {
                                        if let Some(v)=v {b=b.header(k,v);}
                                    }
                                    let r=b.body(Body::empty()).unwrap();
                                    let api=path.starts_with("/api/");
                                    let expected=!extra && host==Some(a.host.as_str())
                                        && (origin.is_none()||origin==Some(a.origin.as_str()))
                                        && (!api||(auth==Some(a.bearer.as_str())
                                            && (method!=Method::POST||(origin==Some(a.origin.as_str())&&mime==Some("application/json")))));
                                    assert_eq!(authorize(&a,&r).is_ok(),expected);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn secret_comparison_checks_length_and_content() {
        assert!(same_secret("Bearer session", "Bearer session"));
        assert!(!same_secret("Bearer session", "Bearer sessioN"));
        assert!(!same_secret("Bearer session", "Bearer session-extra"));
        assert!(!same_secret("", "x"));
        assert!(same_secret("", ""));
    }
    #[test]
    fn duplicate_security_headers_rejected() {
        let a=App{host:"127.0.0.1:7420".into(),origin:"http://127.0.0.1:7420".into(),
            bearer:"Bearer session".into(),schema:Value::Null,
            query:Box::new(|_|Ok(Value::Null)),slots:Arc::new(Semaphore::new(1))};
        let r=axum::http::Request::builder().uri("/api/v1/schema").header("host",a.host.as_str())
            .header("authorization",a.bearer.as_str()).header("authorization",a.bearer.as_str()).body(Body::empty()).unwrap();
        assert_eq!(authorize(&a,&r),Err(StatusCode::UNAUTHORIZED));
    }
}

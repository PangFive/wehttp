//! Shared state, exchange ring buffer, `.htkrules` matching/transform rules,
//! and JSON serialization per `android_app/CONTRACT.md`.

use std::collections::{BTreeSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde::{Deserialize, Serialize};

pub type Headers = Vec<(String, String)>;

pub const APP_NAME: &str = "We HTTP";
pub const LOCAL_HOST: &str = "reqscope.local";
pub const MAX_EXCHANGES: usize = 5000;
pub const MAX_BODY_BYTES: usize = 1024 * 1024; // 1 MiB cap per contract
pub const POLL_MAX_ITEMS: usize = 500;

pub fn header<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub fn set_header(h: &mut Headers, name: &str, value: &str) {
    if let Some(slot) = h.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
        slot.1 = value.to_string();
    } else {
        h.push((name.to_string(), value.to_string()));
    }
}

pub fn remove_header(h: &mut Headers, name: &str) {
    h.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------- requests & responses

#[derive(Clone, Debug)]
pub struct Req {
    pub method: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Req {
    pub fn url(&self) -> String {
        build_url(&self.scheme, &self.host, self.port, &self.path)
    }
}

#[derive(Clone, Debug)]
pub struct Resp {
    pub status: u16,
    pub reason: String,
    pub headers: Headers,
    pub body: Vec<u8>,
}

pub fn default_port(scheme: &str) -> u16 {
    if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("wss") {
        443
    } else {
        80
    }
}

pub fn build_url(scheme: &str, host: &str, port: u16, path: &str) -> String {
    let host_part = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    if port == default_port(scheme) {
        format!("{scheme}://{host_part}{path}")
    } else {
        format!("{scheme}://{host_part}:{port}{path}")
    }
}

/// Split "host:port" (or "[v6]:port") into parts.
pub fn split_host_port(s: &str, default: u16) -> (String, u16) {
    if let Some(rest) = s.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let host = rest[..end].to_string();
            let port = rest[end + 1..]
                .strip_prefix(':')
                .and_then(|p| p.parse().ok())
                .unwrap_or(default);
            return (host, port);
        }
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h.to_string(), p.parse().unwrap_or(default)),
        _ => (s.to_string(), default),
    }
}

/// Parse an absolute URL into (scheme, host, port, path-and-query).
pub fn parse_url(url: &str) -> Option<(String, String, u16, String)> {
    let url = url.trim();
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => ("http".to_string(), url),
    };
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if authority.is_empty() {
        return None;
    }
    let (host, port) = split_host_port(authority, default_port(&scheme));
    let mut path = path.split('#').next().unwrap_or("/").to_string();
    if path.starts_with('?') {
        path.insert(0, '/');
    }
    if path.is_empty() {
        path = "/".into();
    }
    Some((scheme, host, port, path))
}

pub fn parse_headers_text(s: &str) -> Headers {
    s.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() {
                return None;
            }
            let (k, v) = l.split_once(':')?;
            let k = k.trim();
            if k.is_empty() {
                return None;
            }
            Some((k.to_string(), v.trim().to_string()))
        })
        .collect()
}

pub fn reason_phrase(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        410 => "Gone",
        418 => "I'm a teapot",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

pub fn source_from_ua(ua: Option<&str>) -> Option<String> {
    let ua = ua?.trim();
    if ua.is_empty() {
        return None;
    }
    let l = ua.to_ascii_lowercase();
    let known = [
        ("okhttp", "OkHttp"),
        ("dalvik", "Android"),
        ("edg/", "Edge"),
        ("opr/", "Opera"),
        ("chrome/", "Chrome"),
        ("firefox/", "Firefox"),
        ("safari/", "Safari"),
        ("curl/", "curl"),
        ("wget", "Wget"),
        ("python", "Python"),
        ("go-http-client", "Go"),
        ("java", "Java"),
    ];
    for (needle, name) in known {
        if l.contains(needle) {
            return Some(name.into());
        }
    }
    let first: String = ua.split(['/', ' ', ';']).next().unwrap_or("").chars().take(18).collect();
    if first.is_empty() { None } else { Some(first) }
}

// ---------------------------------------------------------------- exchanges

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Pending,
    Done,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Http,
    WebSocket,
    TlsFailure,
}

#[derive(Clone, Debug)]
pub struct Exchange {
    pub id: u64,
    pub kind: Kind,
    pub started: Instant,
    pub started_unix_ms: u64,
    pub client: String,
    pub app: Option<String>,
    pub req: Req,
    pub resp: Option<Resp>,
    pub state: State,
    pub mocked_by: Option<String>,
    pub duration_ms: Option<f64>,
}

impl Exchange {
    fn mime(&self) -> Option<String> {
        let resp = self.resp.as_ref()?;
        let ct = header(&resp.headers, "content-type")?;
        let m = ct.split(';').next()?.trim().to_ascii_lowercase();
        if m.is_empty() { None } else { Some(m) }
    }

    fn state_fields(&self) -> (&'static str, Option<&str>, bool) {
        match (&self.kind, &self.state) {
            (Kind::TlsFailure, State::Failed(why)) => ("tls_failed", Some(why.as_str()), true),
            (_, State::Failed(why)) => ("error", Some(why.as_str()), false),
            (_, State::Pending) => ("pending", None, false),
            (_, State::Done) => ("done", None, false),
        }
    }

    pub fn to_summary_value(&self) -> serde_json::Value {
        let (state, error, tls_failed) = self.state_fields();
        serde_json::json!({
            "id": self.id,
            "ts": self.started_unix_ms,
            "method": self.req.method,
            "scheme": self.req.scheme,
            "host": self.req.host,
            "port": self.req.port,
            "path": self.req.path,
            "status": self.resp.as_ref().map(|r| r.status),
            "durationMs": self.duration_ms.map(|d| d.round() as u64),
            "reqBytes": self.req.body.len() as u64,
            "respBytes": self.resp.as_ref().map(|r| r.body.len() as u64).unwrap_or(0),
            "mime": self.mime(),
            "app": self.app,
            "state": state,
            "error": error,
            "tlsFailed": tls_failed,
        })
    }

    pub fn to_detail_value(&self) -> serde_json::Value {
        let mut obj = self.to_summary_value();
        let map = obj.as_object_mut().expect("summary is object");
        let req_headers: Vec<[&str; 2]> = self
            .req
            .headers
            .iter()
            .map(|(k, v)| [k.as_str(), v.as_str()])
            .collect();
        let req_body = encode_body_for_json(&self.req.headers, &self.req.body);
        let mut req_obj = serde_json::Map::new();
        req_obj.insert("method".into(), serde_json::json!(self.req.method));
        req_obj.insert("url".into(), serde_json::json!(self.req.url()));
        req_obj.insert("headers".into(), serde_json::json!(req_headers));
        for (k, v) in req_body {
            req_obj.insert(k, v);
        }
        map.insert("request".into(), serde_json::Value::Object(req_obj));

        if let Some(resp) = &self.resp {
            let resp_headers: Vec<[&str; 2]> = resp
                .headers
                .iter()
                .map(|(k, v)| [k.as_str(), v.as_str()])
                .collect();
            let resp_body = encode_body_for_json(&resp.headers, &resp.body);
            let mut resp_obj = serde_json::Map::new();
            resp_obj.insert("status".into(), serde_json::json!(resp.status));
            resp_obj.insert("reason".into(), serde_json::json!(resp.reason));
            resp_obj.insert("headers".into(), serde_json::json!(resp_headers));
            for (k, v) in resp_body {
                resp_obj.insert(k, v);
            }
            map.insert("response".into(), serde_json::Value::Object(resp_obj));
        } else {
            map.insert("response".into(), serde_json::Value::Null);
        }
        map.insert("mockedBy".into(), serde_json::json!(self.mocked_by));
        obj
    }
}

fn encode_body_for_json(
    headers: &Headers,
    raw_body: &[u8],
) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    if raw_body.is_empty() {
        map.insert("body".into(), serde_json::json!(""));
        map.insert("bodyEncoding".into(), serde_json::json!("text"));
        return map;
    }
    let decoded = decode_body(headers, raw_body).unwrap_or_else(|_| raw_body.to_vec());
    let truncated = decoded.len() > MAX_BODY_BYTES;
    let slice = if truncated {
        &decoded[..MAX_BODY_BYTES]
    } else {
        &decoded[..]
    };

    // Check UTF-8 (allowing a partial multi-byte sequence at the 1 MiB truncation point)
    let text_prefix_len = match std::str::from_utf8(slice) {
        Ok(_) => Some(slice.len()),
        Err(e) if truncated && e.error_len().is_none() => Some(e.valid_up_to()),
        Err(_) => None,
    };

    let looks_binary = match text_prefix_len {
        None => true,
        Some(len) => {
            let s = &slice[..len];
            s.iter()
                .take(4096)
                .filter(|b| **b < 9 || (**b > 13 && **b < 32))
                .count()
                > 8
        }
    };

    if !looks_binary {
        if let Some(len) = text_prefix_len {
            let text = std::str::from_utf8(&slice[..len]).unwrap_or("");
            map.insert("body".into(), serde_json::json!(text));
            map.insert("bodyEncoding".into(), serde_json::json!("text"));
            map.insert("truncated".into(), serde_json::json!(truncated));
            return map;
        }
    }

    let b64 = base64::engine::general_purpose::STANDARD.encode(slice);
    map.insert("body".into(), serde_json::json!(b64));
    map.insert("bodyBase64".into(), serde_json::json!(b64));
    map.insert("bodyEncoding".into(), serde_json::json!("base64"));
    map.insert("truncated".into(), serde_json::json!(truncated));
    map
}

// ---------------------------------------------------------------- rules

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
pub enum MatchKind {
    Anything,
    UrlContains,
    UrlExact,
    UrlRegex,
    HostIs,
    PathStarts,
}

impl MatchKind {
    pub fn label(self) -> &'static str {
        match self {
            MatchKind::Anything => "any URL",
            MatchKind::UrlContains => "URL contains",
            MatchKind::UrlExact => "URL is exactly",
            MatchKind::UrlRegex => "URL matches regex",
            MatchKind::HostIs => "host is",
            MatchKind::PathStarts => "path starts with",
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(tag = "type")]
pub enum Condition {
    Header { name: String, value: String },
    Query { name: String, value: String },
    ExactQuery { query: String },
    ExactBody { text: String },
    BodyContains { text: String },
    BodyRegex { pattern: String },
    JsonBody { json: String },
    JsonBodyExact { json: String },
    Protocol { https: bool },
    Port { port: u16 },
}

impl Condition {
    pub fn matches(&self, req: &Req, body: &mut Option<Vec<u8>>) -> bool {
        let mut decoded = || -> Vec<u8> {
            body.get_or_insert_with(|| {
                decode_body(&req.headers, &req.body).unwrap_or_else(|_| req.body.clone())
            })
            .clone()
        };
        match self {
            Condition::Header { name, value } => {
                let n = name.trim();
                let v = value.trim().to_ascii_lowercase();
                req.headers.iter().any(|(k, hv)| {
                    k.eq_ignore_ascii_case(n) && (v.is_empty() || hv.to_ascii_lowercase().contains(&v))
                })
            }
            Condition::Query { name, value } => {
                let q = req.path.split_once('?').map(|(_, q)| q).unwrap_or("");
                q.split('&').filter(|kv| !kv.is_empty()).any(|kv| {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    url_decode(k) == name.trim() && (value.is_empty() || url_decode(v) == *value)
                })
            }
            Condition::ExactQuery { query } => {
                let actual = req.path.split_once('?').map(|(_, q)| q).unwrap_or("");
                let expected = query.trim().strip_prefix('?').unwrap_or(query.trim());
                actual == expected
            }
            Condition::ExactBody { text } => String::from_utf8_lossy(&decoded()) == text.as_str(),
            Condition::BodyContains { text } => {
                !text.is_empty() && String::from_utf8_lossy(&decoded()).contains(text.as_str())
            }
            Condition::BodyRegex { pattern } => regex::Regex::new(pattern.trim())
                .map(|r| r.is_match(&String::from_utf8_lossy(&decoded())))
                .unwrap_or(false),
            Condition::JsonBody { json } => {
                let Ok(needle) = serde_json::from_str::<serde_json::Value>(json.trim()) else {
                    return false;
                };
                serde_json::from_slice::<serde_json::Value>(&decoded())
                    .map(|hay| json_subset_matches(&needle, &hay))
                    .unwrap_or(false)
            }
            Condition::JsonBodyExact { json } => {
                let Ok(needle) = serde_json::from_str::<serde_json::Value>(json.trim()) else {
                    return false;
                };
                serde_json::from_slice::<serde_json::Value>(&decoded())
                    .map(|hay| needle == hay)
                    .unwrap_or(false)
            }
            Condition::Protocol { https } => {
                let s = req.scheme.to_ascii_lowercase();
                (s == "https" || s == "wss") == *https
            }
            Condition::Port { port } => req.port == *port,
        }
    }
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn apply_header_edits(h: &mut Headers, text: &str) -> bool {
    let mut changed = false;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(name) = line.strip_prefix('-') {
            let name = name.trim().trim_end_matches(':').trim();
            if header(h, name).is_some() {
                remove_header(h, name);
                changed = true;
            }
        } else if let Some((k, v)) = line.split_once(':') {
            set_header(h, k.trim(), v.trim());
            changed = true;
        }
    }
    changed
}

pub fn find_replace_body(
    headers: &Headers,
    body: &[u8],
    find: &str,
    replace: &str,
    regex: bool,
) -> Result<Option<Vec<u8>>, String> {
    if find.is_empty() {
        return Ok(None);
    }
    let decoded = decode_body(headers, body).unwrap_or_else(|_| body.to_vec());
    let text = String::from_utf8_lossy(&decoded);
    let out = if regex {
        let re = regex::Regex::new(find).map_err(|e| format!("Invalid regex: {e}"))?;
        re.replace_all(&text, replace).into_owned()
    } else {
        text.replace(find, replace)
    };
    Ok((out != text).then(|| out.into_bytes()))
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub enum Action {
    Passthrough,
    Respond {
        status: u16,
        headers: String,
        body: String,
    },
    RespondFile {
        status: u16,
        headers: String,
        path: String,
    },
    Transform {
        #[serde(default)]
        req_json_patch: String,
        #[serde(default)]
        resp_status: u16,
        #[serde(default)]
        resp_json_patch: String,
        #[serde(default)]
        req_headers: String,
        #[serde(default)]
        req_find: String,
        #[serde(default)]
        req_replace: String,
        #[serde(default)]
        req_regex: bool,
        #[serde(default)]
        resp_headers: String,
        #[serde(default)]
        resp_find: String,
        #[serde(default)]
        resp_replace: String,
        #[serde(default)]
        resp_regex: bool,
    },
    Forward {
        target: String,
    },
    Delay {
        ms: u64,
    },
    PauseRequest,
    PauseResponse,
    PauseBoth,
    Close,
    Timeout,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Rule {
    pub id: u64,
    pub enabled: bool,
    pub title: String,
    pub method: String,
    pub kind: MatchKind,
    pub pattern: String,
    #[serde(default)]
    pub websocket: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub json_body_match: String,
    #[serde(default)]
    pub conditions: Vec<Condition>,
    pub action: Action,
}

pub const METHODS: [&str; 11] = [
    "ANY", "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE", "QUERY", "CONNECT",
];

pub fn json_subset_matches(needle: &serde_json::Value, hay: &serde_json::Value) -> bool {
    match (needle, hay) {
        (serde_json::Value::Object(n), serde_json::Value::Object(h)) => n
            .iter()
            .all(|(k, nv)| h.get(k).map(|hv| json_subset_matches(nv, hv)).unwrap_or(false)),
        (serde_json::Value::Array(n), serde_json::Value::Array(h)) => {
            n.len() == h.len() && n.iter().zip(h.iter()).all(|(a, b)| json_subset_matches(a, b))
        }
        _ => needle == hay,
    }
}

pub fn apply_json_patch(doc: &mut serde_json::Value, patch_text: &str) -> Result<bool, String> {
    let trimmed = patch_text.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let ops: Vec<serde_json::Value> =
        serde_json::from_str(trimmed).map_err(|e| format!("Invalid JSON patch: {e}"))?;
    let mut changed = false;
    for op in ops {
        let kind = op.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let path = op.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let tokens: Vec<String> = path
            .strip_prefix('/')
            .unwrap_or(path)
            .split('/')
            .filter(|s| !s.is_empty())
            .map(|t| t.replace("~1", "/").replace("~0", "~"))
            .collect();
        if tokens.is_empty() {
            if matches!(kind, "add" | "replace") {
                if let Some(val) = op.get("value") {
                    *doc = val.clone();
                    changed = true;
                }
            }
            continue;
        }
        let parent_ptr = if tokens.len() <= 1 {
            String::new()
        } else {
            tokens[..tokens.len() - 1]
                .iter()
                .map(|t| format!("/{}", t.replace('~', "~0").replace('/', "~1")))
                .collect::<String>()
        };
        let Some(cur) = (if parent_ptr.is_empty() {
            Some(&mut *doc)
        } else {
            doc.pointer_mut(&parent_ptr)
        }) else {
            continue;
        };
        let last = &tokens[tokens.len() - 1];
        match kind {
            "replace" | "add" => {
                if let Some(val) = op.get("value") {
                    match cur {
                        serde_json::Value::Object(map) => {
                            map.insert(last.clone(), val.clone());
                            changed = true;
                        }
                        serde_json::Value::Array(arr) => {
                            if last == "-" {
                                arr.push(val.clone());
                                changed = true;
                            } else if let Ok(idx) = last.parse::<usize>() {
                                if kind == "add" && idx <= arr.len() {
                                    arr.insert(idx, val.clone());
                                    changed = true;
                                } else if idx < arr.len() {
                                    arr[idx] = val.clone();
                                    changed = true;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "remove" => match cur {
                serde_json::Value::Object(map) => {
                    if map.remove(last).is_some() {
                        changed = true;
                    }
                }
                serde_json::Value::Array(arr) => {
                    if let Ok(idx) = last.parse::<usize>() {
                        if idx < arr.len() {
                            arr.remove(idx);
                            changed = true;
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    Ok(changed)
}

impl Rule {
    pub fn matches(&self, req: &Req, is_ws: bool) -> bool {
        if !self.enabled || self.websocket != is_ws {
            return false;
        }
        if !self.websocket && self.method != "ANY" && !self.method.eq_ignore_ascii_case(&req.method)
        {
            return false;
        }
        let url = req.url();
        let p = self.pattern.trim();
        let url_ok = match self.kind {
            MatchKind::Anything => true,
            MatchKind::UrlContains => !p.is_empty() && url.contains(p),
            MatchKind::UrlExact => {
                url == p || url.trim_end_matches('/') == p.trim_end_matches('/')
            }
            MatchKind::UrlRegex => {
                let normalized = p.replace("\\/", "/");
                regex::Regex::new(&normalized)
                    .map(|r| r.is_match(&url))
                    .unwrap_or(false)
            }
            MatchKind::HostIs => req.host.eq_ignore_ascii_case(p),
            MatchKind::PathStarts => !p.is_empty() && req.path.starts_with(p),
        };
        if !url_ok {
            return false;
        }
        let jm = self.json_body_match.trim();
        if !jm.is_empty() {
            let Ok(needle) = serde_json::from_str::<serde_json::Value>(jm) else {
                return false;
            };
            let decoded = decode_body(&req.headers, &req.body).unwrap_or_else(|_| req.body.clone());
            let Ok(hay) = serde_json::from_slice::<serde_json::Value>(&decoded) else {
                return false;
            };
            if !json_subset_matches(&needle, &hay) {
                return false;
            }
        }
        let mut body_cache = None;
        self.conditions.iter().all(|c| c.matches(req, &mut body_cache))
    }

    pub fn normalize(&mut self) {
        let jm = std::mem::take(&mut self.json_body_match);
        if !jm.trim().is_empty() {
            self.conditions.insert(0, Condition::JsonBody { json: jm });
        }
    }

    pub fn display_name(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.trim().to_string();
        }
        if self.websocket {
            return "WebSocket connections".into();
        }
        let m = if self.method == "ANY" {
            "Any".to_string()
        } else {
            self.method.clone()
        };
        match self.kind {
            MatchKind::Anything => format!("{m} requests"),
            _ => format!("{m} requests where {} {}", self.kind.label(), self.pattern),
        }
    }
}

pub fn parse_rules_file(text: &str, mut next_id: u64) -> Result<Vec<Rule>, String> {
    let clean = text.trim_start_matches('\u{feff}').trim();
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    let root: serde_json::Value =
        serde_json::from_str(clean).map_err(|e| format!("Invalid rules JSON: {e}"))?;

    if root.is_array() {
        let mut rules: Vec<Rule> =
            serde_json::from_value(root).map_err(|e| format!("Invalid rule list: {e}"))?;
        for r in &mut rules {
            r.id = next_id;
            r.normalize();
            next_id += 1;
        }
        return Ok(rules);
    }

    let Some(items) = root.get("items").and_then(|v| v.as_array()) else {
        return Err("Unrecognized rule file format (expected .htkrules or JSON rule array)".into());
    };
    let mut out = Vec::new();
    collect_htk_items(items, &mut next_id, &mut out);
    Ok(out)
}

fn htk_method_name(m: &serde_json::Value) -> String {
    if let Some(ui) = m.get("uiType").and_then(|v| v.as_str()) {
        let u = ui.to_ascii_uppercase();
        if METHODS.contains(&u.as_str()) {
            return u;
        }
    }
    match m.get("method").and_then(|v| v.as_u64()) {
        Some(0) => "GET".into(),
        Some(1) => "POST".into(),
        Some(2) => "PUT".into(),
        Some(3) => "DELETE".into(),
        Some(4) => "PATCH".into(),
        Some(5) => "HEAD".into(),
        Some(6) => "OPTIONS".into(),
        _ => "ANY".into(),
    }
}

fn collect_htk_items(items: &[serde_json::Value], next_id: &mut u64, out: &mut Vec<Rule>) {
    for item in items {
        let item_id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if item_id == "default-group" || item_id.starts_with("default-") {
            continue;
        }
        if let Some(sub) = item.get("items").and_then(|v| v.as_array()) {
            collect_htk_items(sub, next_id, out);
            continue;
        }
        let rtype = item.get("type").and_then(|v| v.as_str()).unwrap_or("http");
        let websocket = rtype == "websocket";
        let enabled = item
            .get("activated")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let mut method = "ANY".to_string();
        let mut kind = MatchKind::Anything;
        let mut pattern = String::new();
        let mut json_body_match = String::new();
        let mut conditions: Vec<Condition> = Vec::new();

        if let Some(matchers) = item.get("matchers").and_then(|v| v.as_array()) {
            for m in matchers {
                match m.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                    "method" => method = htk_method_name(m),
                    "regex-path" | "regex-url" => {
                        let src = m
                            .get("regexSource")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .replace("\\/", "/");
                        let flags = m.get("regexFlags").and_then(|v| v.as_str()).unwrap_or("");
                        kind = MatchKind::UrlRegex;
                        pattern = if flags.contains('i') {
                            format!("(?i){src}")
                        } else {
                            src
                        };
                    }
                    "simple-path" => {
                        let p = m.get("path").and_then(|v| v.as_str()).unwrap_or("");
                        kind = if p.contains("://") {
                            MatchKind::UrlExact
                        } else {
                            MatchKind::UrlContains
                        };
                        pattern = p.to_string();
                    }
                    "host" => {
                        kind = MatchKind::HostIs;
                        pattern = m
                            .get("host")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                    }
                    "hostname" => {
                        kind = MatchKind::HostIs;
                        pattern = m
                            .get("hostname")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                    }
                    "json-body-matching" => {
                        if let Some(body) = m.get("body") {
                            json_body_match = serde_json::to_string_pretty(body).unwrap_or_default();
                        }
                    }
                    "header" => {
                        if let Some(obj) = m.get("headers").and_then(|v| v.as_object()) {
                            for (k, v) in obj {
                                conditions.push(Condition::Header {
                                    name: k.clone(),
                                    value: v.as_str().unwrap_or("").to_string(),
                                });
                            }
                        }
                    }
                    "query" => {
                        if let Some(obj) = m.get("queryObject").and_then(|v| v.as_object()) {
                            for (k, v) in obj {
                                conditions.push(Condition::Query {
                                    name: k.clone(),
                                    value: v
                                        .as_str()
                                        .map(str::to_string)
                                        .unwrap_or_else(|| v.to_string()),
                                });
                            }
                        }
                    }
                    "exact-query-string" => {
                        let q = m.get("query").and_then(|v| v.as_str()).unwrap_or("");
                        conditions.push(Condition::ExactQuery { query: q.into() });
                    }
                    "raw-body" => {
                        let text = m.get("content").and_then(|v| v.as_str()).unwrap_or("");
                        conditions.push(Condition::ExactBody { text: text.into() });
                    }
                    "raw-body-includes" => {
                        let text = m.get("content").and_then(|v| v.as_str()).unwrap_or("");
                        conditions.push(Condition::BodyContains { text: text.into() });
                    }
                    "raw-body-regexp" => {
                        let pat = m
                            .get("regexString")
                            .or_else(|| m.get("regexSource"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        conditions.push(Condition::BodyRegex { pattern: pat.into() });
                    }
                    "json-body" => {
                        if let Some(body) = m.get("body") {
                            conditions.push(Condition::JsonBodyExact {
                                json: serde_json::to_string_pretty(body).unwrap_or_default(),
                            });
                        }
                    }
                    "protocol" => {
                        let proto = m.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
                        conditions.push(Condition::Protocol {
                            https: proto.starts_with("https") || proto.starts_with("wss"),
                        });
                    }
                    "port" => {
                        let port = m
                            .get("port")
                            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
                            .unwrap_or(0) as u16;
                        if port > 0 {
                            conditions.push(Condition::Port { port });
                        }
                    }
                    _ => {}
                }
            }
        }

        let action = item
            .get("steps")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .map(parse_htk_step)
            .unwrap_or(Action::Passthrough);

        let id = *next_id;
        *next_id += 1;
        out.push(Rule {
            id,
            enabled,
            title,
            method,
            kind,
            pattern,
            websocket,
            json_body_match,
            conditions,
            action,
        });
        if let Some(r) = out.last_mut() {
            r.normalize();
        }
    }
}

fn htk_headers_text(v: Option<&serde_json::Value>) -> String {
    v.and_then(|v| v.as_object())
        .map(|obj| {
            obj.iter()
                .map(|(k, v)| match v {
                    serde_json::Value::Null => format!("-{k}"),
                    serde_json::Value::String(s) => format!("{k}: {s}"),
                    other => format!("{k}: {other}"),
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn htk_update_headers(t: Option<&serde_json::Value>) -> String {
    htk_headers_text(t.and_then(|t| t.get("updateHeaders")))
}

fn htk_match_replace(t: Option<&serde_json::Value>) -> (String, String, bool) {
    let Some(pair) = t
        .and_then(|t| t.get("matchReplaceBody"))
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|p| p.as_array())
    else {
        return Default::default();
    };
    let repl = pair.get(1).and_then(|v| v.as_str()).unwrap_or("").to_string();
    match pair.first() {
        Some(serde_json::Value::String(s)) => (s.clone(), repl, false),
        Some(obj) => {
            let src = obj
                .get("regexSource")
                .or_else(|| obj.get("source"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let flags = obj
                .get("flags")
                .or_else(|| obj.get("regexFlags"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let src = if flags.contains('i') {
                format!("(?i){src}")
            } else {
                src
            };
            (src, repl, true)
        }
        None => Default::default(),
    }
}

fn parse_htk_step(step: &serde_json::Value) -> Action {
    let stype = step.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let ui_type = step.get("uiType").and_then(|v| v.as_str()).unwrap_or("");

    if ui_type == "response-breakpoint" {
        return Action::PauseResponse;
    }
    if ui_type == "request-breakpoint" {
        return Action::PauseRequest;
    }
    if ui_type == "req-res-breakpoint" {
        return Action::PauseBoth;
    }
    if ui_type == "req-res-transformer"
        || step.get("transformRequest").is_some()
        || step.get("transformResponse").is_some()
    {
        let req_json_patch = step
            .get("transformRequest")
            .and_then(|t| t.get("patchJsonBody"))
            .and_then(|p| serde_json::to_string_pretty(p).ok())
            .unwrap_or_default();
        let resp_status = step
            .get("transformResponse")
            .and_then(|t| t.get("replaceStatus"))
            .and_then(|s| s.as_u64())
            .unwrap_or(0) as u16;
        let resp_json_patch = step
            .get("transformResponse")
            .and_then(|t| t.get("patchJsonBody"))
            .and_then(|p| serde_json::to_string_pretty(p).ok())
            .unwrap_or_default();
        let treq = step.get("transformRequest");
        let tresp = step.get("transformResponse");
        let (req_find, req_replace, req_regex) = htk_match_replace(treq);
        let (resp_find, resp_replace, resp_regex) = htk_match_replace(tresp);
        return Action::Transform {
            req_json_patch,
            resp_status,
            resp_json_patch,
            req_headers: htk_update_headers(treq),
            req_find,
            req_replace,
            req_regex,
            resp_headers: htk_update_headers(tresp),
            resp_find,
            resp_replace,
            resp_regex,
        };
    }

    match stype {
        "file" => Action::RespondFile {
            status: step.get("status").and_then(|v| v.as_u64()).unwrap_or(200) as u16,
            headers: htk_headers_text(step.get("headers")),
            path: step
                .get("filePath")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        },
        "close-connection" => Action::Close,
        "timeout" => Action::Timeout,
        "delay" => Action::Delay {
            ms: step.get("delayMs").and_then(|v| v.as_u64()).unwrap_or(1000),
        },
        "forward-to-location" => Action::Forward {
            target: step
                .get("forwardingTo")
                .or_else(|| step.get("target"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        },
        "simple" => {
            let status = step.get("status").and_then(|v| v.as_u64()).unwrap_or(200) as u16;
            let body = step
                .get("data")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let headers = step
                .get("headers")
                .and_then(|v| v.as_object())
                .map(|obj| {
                    obj.iter()
                        .map(|(k, v)| {
                            let vs = v
                                .as_str()
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| v.to_string());
                            format!("{k}: {vs}")
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            Action::Respond {
                status,
                headers,
                body,
            }
        }
        _ => Action::Passthrough,
    }
}

// ---------------------------------------------------------------- location override

fn default_true() -> bool {
    true
}

fn default_accuracy() -> f64 {
    6.5
}

fn default_poi_mode() -> String {
    "auto".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocationOverrideConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub lat: f64,
    #[serde(default)]
    pub lng: f64,
    #[serde(default)]
    pub altitude: f64,
    #[serde(default = "default_true")]
    pub override_altitude: bool,
    #[serde(default)]
    pub override_accuracy: bool,
    #[serde(default = "default_accuracy")]
    pub accuracy: f64,
    #[serde(default)]
    pub override_address: bool,
    #[serde(default)]
    pub point_of_interest: String,
    #[serde(default)]
    pub poi_place: String,
    #[serde(default = "default_poi_mode")]
    pub poi_mode: String,
    #[serde(default)]
    pub city: String,
    #[serde(default)]
    pub province: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub hosts: Vec<String>,
}

impl Default for LocationOverrideConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            lat: 0.0,
            lng: 0.0,
            altitude: 0.0,
            override_altitude: true,
            override_accuracy: false,
            accuracy: default_accuracy(),
            override_address: false,
            point_of_interest: String::new(),
            poi_place: String::new(),
            poi_mode: default_poi_mode(),
            city: String::new(),
            province: String::new(),
            address: String::new(),
            hosts: Vec::new(),
        }
    }
}

fn is_lat_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "lat"
            | "latitude"
            | "lintang"
            | "gps_lat"
            | "user_lat"
            | "lokasi_lat"
            | "cur_lat"
            | "current_lat"
            | "loc_lat"
    )
}

fn is_lng_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "long"
            | "lng"
            | "lon"
            | "longitude"
            | "bujur"
            | "gps_lng"
            | "gps_long"
            | "user_lng"
            | "user_long"
            | "lokasi_lng"
            | "lokasi_long"
            | "cur_lng"
            | "cur_long"
            | "current_lng"
            | "current_long"
            | "loc_lng"
            | "loc_long"
    )
}

fn is_alt_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "altitude" | "alt" | "elevation" | "ketinggian" | "gps_altitude"
    )
}

fn is_acc_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "accuracy" | "acc" | "gps_accuracy" | "horizontal_accuracy"
    )
}

fn is_poi_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "point_of_interest" | "poi" | "kecamatan" | "subdistrict" | "district" | "sub_locality" | "sublocality"
    )
}

fn is_city_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "kota" | "city" | "kabupaten" | "locality"
    )
}

fn is_province_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "provinsi" | "province" | "state" | "admin_area"
    )
}

fn is_address_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "alamat"
            | "address"
            | "full_address"
            | "alamat_lengkap"
            | "formatted_address"
            | "street_address"
            | "lokasi_alamat"
    )
}

fn is_numeric_json_val(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Number(_) => true,
        serde_json::Value::String(s) => s.trim().parse::<f64>().is_ok(),
        _ => false,
    }
}

fn replace_numeric_json_val(slot: &mut serde_json::Value, new_val: f64) -> bool {
    match slot {
        serde_json::Value::Number(_) => {
            if let Some(n) = serde_json::Number::from_f64(new_val) {
                *slot = serde_json::Value::Number(n);
                return true;
            }
            false
        }
        serde_json::Value::String(s) => {
            if s.trim().parse::<f64>().is_ok() {
                *slot = serde_json::Value::String(format!("{new_val}"));
                return true;
            }
            false
        }
        _ => false,
    }
}

fn replace_string_json_val(slot: &mut serde_json::Value, new_val: &str) -> bool {
    if new_val.trim().is_empty() {
        return false;
    }
    if matches!(slot, serde_json::Value::String(_)) {
        *slot = serde_json::Value::String(new_val.trim().to_string());
        return true;
    }
    false
}

fn natural_entropy_u64() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let c = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or_else(|_| now_unix_ms());
    // SplitMix64 mixing so rapid calls always vary naturally
    let mut z = nanos.wrapping_add(c.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Produces a natural Android Location.getAccuracy() value: small jitter around
/// `base` rounded to millimetres, then widened from IEEE-754 f32 -> f64
/// (e.g. 4.304999828338623, 5.085000038146973) just like Android FusedLocation.
fn jittered_accuracy(base: f64) -> f64 {
    let b = if base.is_finite() && base > 0.5 { base } else { 6.5 };
    let r = natural_entropy_u64();
    let unit = ((r & 0xFFFF) as f64) / 65535.0; // 0.0 .. 1.0
    let delta = (unit - 0.5) * 0.5; // +/- 0.25m
    let mut milli = ((b + delta).max(1.0) * 1000.0).round() as i64;
    // Avoid exact dyadic fractions (.000, .125, .250, .500, etc.)
    if milli % 125 == 0 {
        milli += if (r & 0x1_0000) == 0 { 3 } else { -3 };
    }
    ((milli as f64 / 1000.0) as f32) as f64
}

/// Produces a natural Android GNSS altitude: small +/- 0.4m drift in 0.1m steps,
/// widened from IEEE-754 f32 -> f64 (e.g. 21.700000762939453, 11.300000190734863)
/// so it never appears as an unnatural exact integer like 11.0.
fn jittered_altitude(base: f64) -> f64 {
    let b = if base.is_finite() { base } else { 0.0 };
    let r = natural_entropy_u64();
    let unit = ((r & 0xFFFF) as f64) / 65535.0; // 0.0 .. 1.0
    let delta = (unit - 0.5) * 0.8; // +/- 0.4m
    let mut tenths = ((b + delta) * 10.0).round() as i64;
    // Avoid .0 and .5 (exact binary fractions) so f32 -> f64 matches real GNSS
    if tenths.rem_euclid(5) == 0 {
        tenths += if (r & 0x1_0000) == 0 { 1 } else { -1 };
    }
    ((tenths as f64 / 10.0) as f32) as f64
}

fn host_matches_filter(host: &str, filters: &[String]) -> bool {
    if filters.is_empty() {
        return true;
    }
    let h = normalize_passthrough_host(host);
    if h.is_empty() {
        return false;
    }
    for raw in filters {
        let pat = normalize_passthrough_host(raw);
        if pat.is_empty() {
            continue;
        }
        if h == pat {
            return true;
        }
        if let Some(suffix) = pat.strip_prefix("*.") {
            if h == suffix
                || (h.len() > suffix.len()
                    && h.ends_with(suffix)
                    && h.as_bytes()[h.len() - suffix.len() - 1] == b'.')
            {
                return true;
            }
        }
    }
    false
}

fn is_geo_position_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "position" | "biasposition" | "bias_position" | "coordinates"
    )
}

fn is_geo_coord_array(arr: &[serde_json::Value]) -> bool {
    if arr.len() != 2 && arr.len() != 3 {
        return false;
    }
    let (Some(lng), Some(lat)) = (arr[0].as_f64(), arr[1].as_f64()) else {
        return false;
    };
    if !lng.is_finite() || !lat.is_finite() {
        return false;
    }
    if lng.abs() > 180.0 || lat.abs() > 90.0 {
        return false;
    }
    if lng == 0.0 && lat == 0.0 {
        return false;
    }
    // Require at least one fractional coordinate to avoid rewriting integer UI pairs like [1, 2]
    if lng.fract() == 0.0 && lat.fract() == 0.0 {
        return false;
    }
    if arr.len() == 3 {
        match arr[2].as_f64() {
            Some(z) if z.is_finite() => {}
            _ => return false,
        }
    }
    true
}

fn first_non_empty<'a>(items: &[&'a str]) -> &'a str {
    items
        .iter()
        .copied()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

fn is_mode_presensi_key(k: &str) -> bool {
    matches!(
        k.to_ascii_lowercase().as_str(),
        "mode_presensi" | "modepresensi"
    )
}

fn parse_json_i64(v: &serde_json::Value) -> Option<i64> {
    match v {
        serde_json::Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        serde_json::Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn resolve_poi_value<'a>(
    cfg: &'a LocationOverrideConfig,
    mode_presensi: Option<i64>,
    has_address: bool,
    orig_poi: &str,
    orig_city: &str,
) -> &'a str {
    match cfg.poi_mode.trim().to_ascii_lowercase().as_str() {
        "place" => first_non_empty(&[&cfg.poi_place, &cfg.point_of_interest, &cfg.city]),
        "city" => first_non_empty(&[&cfg.city, &cfg.point_of_interest, &cfg.poi_place]),
        "district" => first_non_empty(&[&cfg.point_of_interest, &cfg.city, &cfg.poi_place]),
        _ => {
            // Primary: detect directly from mode_presensi when present
            // 0 = WFO (nama kantor/tempat), 1 = WFH (kecamatan), 2 = DL (kota/kab),
            // 3 = DLDK, 6 = Translok, 7 = Tugas Luar Kantor (nama tempat)
            if let Some(mode) = mode_presensi {
                match mode {
                    1 => return first_non_empty(&[&cfg.point_of_interest, &cfg.city, &cfg.poi_place]),
                    2 => return first_non_empty(&[&cfg.city, &cfg.point_of_interest, &cfg.poi_place]),
                    0 | 3 | 6 | 7 => {
                        return first_non_empty(&[&cfg.poi_place, &cfg.point_of_interest, &cfg.city]);
                    }
                    _ => {}
                }
            }
            // Fallback for payloads without mode_presensi
            if has_address {
                return first_non_empty(&[&cfg.poi_place, &cfg.point_of_interest, &cfg.city]);
            }
            let op = orig_poi.trim().to_ascii_lowercase();
            let oc = orig_city.trim().to_ascii_lowercase();
            let looks_city = (!oc.is_empty() && op == oc)
                || op.starts_with("kota ")
                || op.starts_with("kabupaten ")
                || op.starts_with("kab. ")
                || op.starts_with("kab ");
            if looks_city {
                return first_non_empty(&[&cfg.city, &cfg.point_of_interest, &cfg.poi_place]);
            }
            let looks_district = op.starts_with("kecamatan ")
                || op.starts_with("kec. ")
                || op.starts_with("kec ");
            if looks_district {
                return first_non_empty(&[&cfg.point_of_interest, &cfg.city, &cfg.poi_place]);
            }
            first_non_empty(&[&cfg.poi_place, &cfg.point_of_interest, &cfg.city])
        }
    }
}

fn rewrite_json_location(
    val: &mut serde_json::Value,
    cfg: &LocationOverrideConfig,
    changed: &mut BTreeSet<&'static str>,
) {
    match val {
        serde_json::Value::Object(map) => {
            // 1. GeoJSON [lng, lat] / [lng, lat, alt] coordinate arrays (e.g. AWS Location Service Position)
            for (k, v) in map.iter_mut() {
                if is_geo_position_key(k) {
                    if let serde_json::Value::Array(arr) = v {
                        if is_geo_coord_array(arr) {
                            let mut updated = false;
                            if let Some(n) = serde_json::Number::from_f64(cfg.lng) {
                                arr[0] = serde_json::Value::Number(n);
                                updated = true;
                            }
                            if let Some(n) = serde_json::Number::from_f64(cfg.lat) {
                                arr[1] = serde_json::Value::Number(n);
                                updated = true;
                            }
                            if arr.len() == 3 && cfg.override_altitude {
                                if let Some(n) =
                                    serde_json::Number::from_f64(jittered_altitude(cfg.altitude))
                                {
                                    arr[2] = serde_json::Value::Number(n);
                                }
                            }
                            if updated {
                                changed.insert("position");
                            }
                        }
                    }
                }
            }

            // 2. Separate lat + lng fields in the same object
            let has_lat = map.iter().any(|(k, v)| is_lat_key(k) && is_numeric_json_val(v));
            let has_lng = map.iter().any(|(k, v)| is_lng_key(k) && is_numeric_json_val(v));
            if has_lat && has_lng {
                let mode_presensi = map.iter().find_map(|(k, v)| {
                    if is_mode_presensi_key(k) {
                        parse_json_i64(v)
                    } else {
                        None
                    }
                });
                let has_address = map.iter().any(|(k, v)| {
                    is_address_key(k)
                        && matches!(v, serde_json::Value::String(s) if !s.trim().is_empty())
                });
                let orig_city = map
                    .iter()
                    .find_map(|(k, v)| {
                        if is_city_key(k) {
                            v.as_str().map(|s| s.to_string())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                for (k, v) in map.iter_mut() {
                    if is_lat_key(k) && replace_numeric_json_val(v, cfg.lat) {
                        changed.insert("lat");
                    } else if is_lng_key(k) && replace_numeric_json_val(v, cfg.lng) {
                        changed.insert("lng");
                    } else if cfg.override_altitude
                        && is_alt_key(k)
                        && replace_numeric_json_val(v, jittered_altitude(cfg.altitude))
                    {
                        changed.insert("altitude");
                    } else if cfg.override_accuracy
                        && is_acc_key(k)
                        && replace_numeric_json_val(v, jittered_accuracy(cfg.accuracy))
                    {
                        changed.insert("accuracy");
                    } else if cfg.override_address {
                        if is_poi_key(k) {
                            let orig_poi = v.as_str().unwrap_or("").to_string();
                            let poi_val = resolve_poi_value(
                                cfg,
                                mode_presensi,
                                has_address,
                                &orig_poi,
                                &orig_city,
                            );
                            if replace_string_json_val(v, poi_val) {
                                changed.insert("poi");
                            }
                        } else if is_city_key(k) && replace_string_json_val(v, &cfg.city) {
                            changed.insert("city");
                        } else if is_province_key(k) && replace_string_json_val(v, &cfg.province) {
                            changed.insert("province");
                        } else if is_address_key(k) && replace_string_json_val(v, &cfg.address) {
                            changed.insert("address");
                        }
                    }
                }
            }
            for (_, child) in map.iter_mut() {
                rewrite_json_location(child, cfg, changed);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr.iter_mut() {
                rewrite_json_location(item, cfg, changed);
            }
        }
        _ => {}
    }
}

fn rewrite_kv_pairs(
    pairs: &mut [(String, String)],
    cfg: &LocationOverrideConfig,
    changed: &mut BTreeSet<&'static str>,
) -> bool {
    let has_lat = pairs
        .iter()
        .any(|(k, v)| is_lat_key(k) && v.trim().parse::<f64>().is_ok());
    let has_lng = pairs
        .iter()
        .any(|(k, v)| is_lng_key(k) && v.trim().parse::<f64>().is_ok());
    if !(has_lat && has_lng) {
        return false;
    }
    let mode_presensi = pairs.iter().find_map(|(k, v)| {
        if is_mode_presensi_key(k) {
            v.trim().parse::<i64>().ok()
        } else {
            None
        }
    });
    let has_address = pairs
        .iter()
        .any(|(k, v)| is_address_key(k) && !v.trim().is_empty());
    let orig_city = pairs
        .iter()
        .find_map(|(k, v)| if is_city_key(k) { Some(v.clone()) } else { None })
        .unwrap_or_default();
    let mut modified = false;
    for (k, v) in pairs.iter_mut() {
        if is_lat_key(k) && v.trim().parse::<f64>().is_ok() {
            *v = format!("{}", cfg.lat);
            changed.insert("lat");
            modified = true;
        } else if is_lng_key(k) && v.trim().parse::<f64>().is_ok() {
            *v = format!("{}", cfg.lng);
            changed.insert("lng");
            modified = true;
        } else if cfg.override_altitude && is_alt_key(k) && v.trim().parse::<f64>().is_ok() {
            *v = format!("{}", jittered_altitude(cfg.altitude));
            changed.insert("altitude");
            modified = true;
        } else if cfg.override_accuracy && is_acc_key(k) && v.trim().parse::<f64>().is_ok() {
            *v = format!("{}", jittered_accuracy(cfg.accuracy));
            changed.insert("accuracy");
            modified = true;
        } else if cfg.override_address {
            if is_poi_key(k) {
                let poi_val = resolve_poi_value(cfg, mode_presensi, has_address, v, &orig_city);
                if !poi_val.is_empty() {
                    *v = poi_val.to_string();
                    changed.insert("poi");
                    modified = true;
                }
            } else if is_city_key(k) && !cfg.city.trim().is_empty() {
                *v = cfg.city.trim().to_string();
                changed.insert("city");
                modified = true;
            } else if is_province_key(k) && !cfg.province.trim().is_empty() {
                *v = cfg.province.trim().to_string();
                changed.insert("province");
                modified = true;
            } else if is_address_key(k) && !cfg.address.trim().is_empty() {
                *v = cfg.address.trim().to_string();
                changed.insert("address");
                modified = true;
            }
        }
    }
    modified
}

fn url_decode_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse_urlencoded(input: &str) -> Vec<(String, String)> {
    input
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((k, v)) => (url_decode_component(k), url_decode_component(v)),
            None => (url_decode_component(part), String::new()),
        })
        .collect()
}

fn serialize_urlencoded(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode_component(k), url_encode_component(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn apply_location_override(cfg: &LocationOverrideConfig, req: &mut Req) -> Option<String> {
    if !cfg.enabled || !host_matches_filter(&req.host, &cfg.hosts) {
        return None;
    }

    let mut changed: BTreeSet<&'static str> = BTreeSet::new();

    // 1. Check URL query string
    if let Some((path_only, query)) = req.path.split_once('?') {
        let mut pairs = parse_urlencoded(query);
        if rewrite_kv_pairs(&mut pairs, cfg, &mut changed) {
            req.path = format!("{path_only}?{}", serialize_urlencoded(&pairs));
        }
    }

    // 2. Check request body (JSON or x-www-form-urlencoded)
    if !req.body.is_empty() {
        let decoded = decode_body(&req.headers, &req.body).unwrap_or_else(|_| req.body.clone());
        let ct = header(&req.headers, "content-type")
            .unwrap_or("")
            .to_ascii_lowercase();

        if ct.contains("application/x-www-form-urlencoded") {
            if let Ok(text) = std::str::from_utf8(&decoded) {
                let mut pairs = parse_urlencoded(text);
                if rewrite_kv_pairs(&mut pairs, cfg, &mut changed) {
                    remove_header(&mut req.headers, "content-encoding");
                    req.body = serialize_urlencoded(&pairs).into_bytes();
                    set_header(&mut req.headers, "Content-Length", &req.body.len().to_string());
                }
            }
        } else if let Ok(mut doc) = serde_json::from_slice::<serde_json::Value>(&decoded) {
            let before = changed.len();
            rewrite_json_location(&mut doc, cfg, &mut changed);
            if changed.len() > before {
                if let Ok(bytes) = serde_json::to_vec(&doc) {
                    remove_header(&mut req.headers, "content-encoding");
                    req.body = bytes;
                    set_header(&mut req.headers, "Content-Length", &req.body.len().to_string());
                }
            }
        }
    }

    if changed.is_empty() {
        None
    } else {
        let list: Vec<&str> = changed.into_iter().collect();
        Some(format!("API Location ({})", list.join(", ")))
    }
}

// ---------------------------------------------------------------- shared

pub struct Shared {
    pub exchanges: Mutex<VecDeque<Exchange>>,
    next_id: AtomicU64,
    pub rules: RwLock<Vec<Rule>>,
    pub location_override: RwLock<LocationOverrideConfig>,
    pub capture_paused: AtomicBool,
    pub ignore_upstream_tls: AtomicBool,
    pub auto_passthrough_tls: AtomicBool,
    pub passthrough_hosts: RwLock<BTreeSet<String>>,
    pub passthrough_version: AtomicU64,
    pub proxy_running: AtomicBool,
    pub tun_running: AtomicBool,
    pub proxy_port: AtomicU16,
    pub bytes_up: AtomicU64,
    pub bytes_down: AtomicU64,
    pub ca: RwLock<Result<Arc<crate::certs::Ca>, String>>,
    pub tls_secure: Arc<rustls::ClientConfig>,
    pub tls_insecure: Arc<rustls::ClientConfig>,
    pub data_dir: PathBuf,
}

fn normalize_passthrough_host(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

impl Shared {
    pub fn new(data_dir: &Path) -> Result<Shared, String> {
        let ca = crate::certs::Ca::load_or_create(data_dir)?;
        let (secure, insecure) = crate::certs::client_configs();
        Ok(Shared {
            exchanges: Mutex::new(VecDeque::with_capacity(256)),
            next_id: AtomicU64::new(1),
            rules: RwLock::new(Vec::new()),
            location_override: RwLock::new(LocationOverrideConfig::default()),
            capture_paused: AtomicBool::new(false),
            ignore_upstream_tls: AtomicBool::new(false),
            auto_passthrough_tls: AtomicBool::new(false),
            passthrough_hosts: RwLock::new(BTreeSet::new()),
            passthrough_version: AtomicU64::new(0),
            proxy_running: AtomicBool::new(false),
            tun_running: AtomicBool::new(false),
            proxy_port: AtomicU16::new(0),
            bytes_up: AtomicU64::new(0),
            bytes_down: AtomicU64::new(0),
            ca: RwLock::new(Ok(ca)),
            tls_secure: secure,
            tls_insecure: insecure,
            data_dir: data_dir.to_path_buf(),
        })
    }

    pub fn is_passthrough_host(&self, host: &str) -> bool {
        let h = normalize_passthrough_host(host);
        if h.is_empty() {
            return false;
        }
        let hosts = self.passthrough_hosts.read().unwrap();
        if hosts.contains(&h) {
            return true;
        }
        for pat in hosts.iter() {
            if let Some(suffix) = pat.strip_prefix("*.") {
                if h == suffix || (h.len() > suffix.len() && h.ends_with(suffix) && h.as_bytes()[h.len() - suffix.len() - 1] == b'.') {
                    return true;
                }
            }
        }
        false
    }

    pub fn add_passthrough_host(&self, host: &str) -> bool {
        let h = normalize_passthrough_host(host);
        if h.is_empty() || h == "unknown" {
            return false;
        }
        let inserted = self.passthrough_hosts.write().unwrap().insert(h);
        if inserted {
            self.passthrough_version.fetch_add(1, Ordering::Relaxed);
        }
        inserted
    }

    pub fn set_passthrough_config_json(&self, json: &str) -> Result<(), String> {
        let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("invalid json: {e}"))?;
        let obj = v.as_object().ok_or_else(|| "expected JSON object".to_string())?;
        if let Some(auto) = obj.get("autoTlsFailed").and_then(|b| b.as_bool()) {
            self.auto_passthrough_tls.store(auto, Ordering::Relaxed);
        }
        if let Some(arr) = obj.get("hosts").and_then(|a| a.as_array()) {
            let mut next = BTreeSet::new();
            for item in arr {
                if let Some(s) = item.as_str() {
                    let h = normalize_passthrough_host(s);
                    if !h.is_empty() && h != "unknown" {
                        next.insert(h);
                    }
                }
            }
            *self.passthrough_hosts.write().unwrap() = next;
        }
        self.passthrough_version.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    pub fn get_passthrough_config_json(&self) -> String {
        let auto = self.auto_passthrough_tls.load(Ordering::Relaxed);
        let hosts: Vec<String> = self.passthrough_hosts.read().unwrap().iter().cloned().collect();
        serde_json::json!({
            "autoTlsFailed": auto,
            "hosts": hosts,
        })
        .to_string()
    }

    pub fn set_location_override_json(&self, json: &str) -> Result<(), String> {
        let cfg: LocationOverrideConfig =
            serde_json::from_str(json).map_err(|e| format!("invalid location override json: {e}"))?;
        *self.location_override.write().unwrap() = cfg;
        Ok(())
    }

    pub fn get_location_override_json(&self) -> String {
        let cfg = self.location_override.read().unwrap().clone();
        serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn apply_location_override(&self, req: &mut Req) -> Option<String> {
        let cfg = self.location_override.read().unwrap().clone();
        apply_location_override(&cfg, req)
    }

    pub fn capturing(&self) -> bool {
        !self.capture_paused.load(Ordering::Relaxed)
    }

    pub fn add_exchange(
        &self,
        kind: Kind,
        req: &Req,
        client: String,
        app: Option<String>,
    ) -> u64 {
        let mut xs = self.exchanges.lock().unwrap();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        while xs.len() >= MAX_EXCHANGES {
            xs.pop_front();
        }
        xs.push_back(Exchange {
            id,
            kind,
            started: Instant::now(),
            started_unix_ms: now_unix_ms(),
            client,
            app,
            req: req.clone(),
            resp: None,
            state: State::Pending,
            mocked_by: None,
            duration_ms: None,
        });
        id
    }

    pub fn update(&self, id: u64, f: impl FnOnce(&mut Exchange)) {
        let mut xs = self.exchanges.lock().unwrap();
        if let Ok(i) = xs.binary_search_by_key(&id, |x| x.id) {
            f(&mut xs[i]);
        }
    }

    pub fn finish(&self, id: Option<u64>, resp: &Resp) {
        if let Some(id) = id {
            let resp = resp.clone();
            self.update(id, move |x| {
                x.duration_ms = Some(x.started.elapsed().as_secs_f64() * 1000.0);
                x.resp = Some(resp);
                x.state = State::Done;
            });
        }
    }

    pub fn fail(&self, id: Option<u64>, why: impl Into<String>) {
        if let Some(id) = id {
            let why = why.into();
            self.update(id, move |x| {
                x.duration_ms = Some(x.started.elapsed().as_secs_f64() * 1000.0);
                x.state = State::Failed(why);
            });
        }
    }

    pub fn match_rule(&self, req: &Req) -> Option<Rule> {
        self.rules
            .read()
            .unwrap()
            .iter()
            .find(|r| r.matches(req, false))
            .cloned()
    }

    pub fn match_rule_ws(&self, req: &Req) -> Option<Rule> {
        self.rules
            .read()
            .unwrap()
            .iter()
            .find(|r| r.matches(req, true))
            .cloned()
    }

    pub fn set_rules_json(&self, json: &str) -> Result<(), String> {
        let parsed = parse_rules_file(json, 1)?;
        *self.rules.write().unwrap() = parsed;
        Ok(())
    }

    pub fn get_rules_json(&self) -> String {
        let rules = self.rules.read().unwrap();
        serde_json::to_string(&*rules).unwrap_or_else(|_| "[]".into())
    }

    pub fn clear_exchanges(&self) {
        self.exchanges.lock().unwrap().clear();
    }

    pub fn poll_events_json(&self, since_id: u64) -> String {
        let xs = self.exchanges.lock().unwrap();
        let start = xs.partition_point(|x| x.id <= since_id);
        let items: Vec<serde_json::Value> = xs
            .iter()
            .skip(start)
            .take(POLL_MAX_ITEMS)
            .map(|x| x.to_summary_value())
            .collect();
        serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
    }

    pub fn get_exchange_json(&self, id: u64) -> String {
        let xs = self.exchanges.lock().unwrap();
        match xs.binary_search_by_key(&id, |x| x.id) {
            Ok(i) => serde_json::to_string(&xs[i].to_detail_value())
                .unwrap_or_else(|e| serde_json::json!({"error": e.to_string()}).to_string()),
            Err(_) => serde_json::json!({"error": "exchange not found"}).to_string(),
        }
    }

    pub fn stats_json(&self) -> String {
        let count = self.exchanges.lock().unwrap().len();
        let running = self.proxy_running.load(Ordering::Relaxed);
        let tun = self.tun_running.load(Ordering::Relaxed);
        let port = self.proxy_port.load(Ordering::Relaxed);
        let bytes_up = self.bytes_up.load(Ordering::Relaxed);
        let bytes_down = self.bytes_down.load(Ordering::Relaxed);
        let passthrough_ver = self.passthrough_version.load(Ordering::Relaxed);
        serde_json::json!({
            "running": running,
            "tun": tun,
            "port": port,
            "count": count,
            "bytesUp": bytes_up,
            "bytesDown": bytes_down,
            "passthroughVersion": passthrough_ver,
        })
        .to_string()
    }
}

// ---------------------------------------------------------------- body decompression

pub fn decode_body(headers: &[(String, String)], body: &[u8]) -> Result<Vec<u8>, String> {
    let enc = header(headers, "content-encoding")
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut data = body.to_vec();
    if enc.is_empty() || body.is_empty() {
        return Ok(data);
    }
    for e in enc.split(',').map(|s| s.trim()).rev() {
        let mut out = Vec::new();
        match e {
            "identity" | "" => continue,
            "gzip" | "x-gzip" => {
                flate2::read::MultiGzDecoder::new(&data[..])
                    .read_to_end(&mut out)
                    .map_err(|e| format!("gzip: {e}"))?;
            }
            "deflate" => {
                if flate2::read::ZlibDecoder::new(&data[..])
                    .read_to_end(&mut out)
                    .is_err()
                {
                    out.clear();
                    flate2::read::DeflateDecoder::new(&data[..])
                        .read_to_end(&mut out)
                        .map_err(|e| format!("deflate: {e}"))?;
                }
            }
            "br" => {
                brotli_decompressor::Decompressor::new(&data[..], 4096)
                    .read_to_end(&mut out)
                    .map_err(|e| format!("brotli: {e}"))?;
            }
            other => return Err(format!("can't decode '{other}' encoding")),
        }
        data = out;
    }
    Ok(data)
}

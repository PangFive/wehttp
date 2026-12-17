//! Shared state between the proxy (background tasks) and the window.

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

pub type Headers = Vec<(String, String)>;

pub const APP_NAME: &str = "ReqScope";
pub const LOCAL_HOST: &str = "reqscope.local";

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

// ---------------------------------------------------------------- requests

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

pub fn headers_to_text(h: &Headers) -> String {
    h.iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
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

pub fn source_from_ua(ua: Option<&str>) -> String {
    let Some(ua) = ua else {
        return "Unknown".into();
    };
    let l = ua.to_ascii_lowercase();
    let known = [
        ("edg/", "Edge"),
        ("opr/", "Opera"),
        ("brave", "Brave"),
        ("chrome/", "Chrome"),
        ("firefox/", "Firefox"),
        ("safari/", "Safari"),
        ("curl/", "curl"),
        ("wget", "Wget"),
        ("python", "Python"),
        ("node", "Node.js"),
        ("axios", "Node.js"),
        ("undici", "Node.js"),
        ("okhttp", "Android app"),
        ("dalvik", "Android"),
        ("cfnetwork", "iOS app"),
        ("go-http-client", "Go"),
        ("java", "Java"),
        ("powershell", "PowerShell"),
        ("postman", "Postman"),
        ("insomnia", "Insomnia"),
        ("reqscope", APP_NAME),
    ];
    for (needle, name) in known {
        if l.contains(needle) {
            return name.into();
        }
    }
    ua.split(['/', ' ', ';'])
        .next()
        .unwrap_or("Unknown")
        .chars()
        .take(18)
        .collect()
}

// ---------------------------------------------------------------- exchanges

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Pending,
    Paused,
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
pub struct EditReq {
    pub method: String,
    pub url: String,
    pub headers: String,
    pub body: String,
    pub orig_body: Vec<u8>,
    pub orig_text: String,
}

#[derive(Clone, Debug)]
pub struct EditResp {
    pub status: String,
    pub headers: String,
    pub body: String,
    pub orig_body: Vec<u8>,
    pub orig_text: String,
}

impl EditReq {
    pub fn from_req(r: &Req) -> Self {
        let text = editable_text(&r.headers, &r.body);
        EditReq {
            method: r.method.clone(),
            url: r.url(),
            headers: headers_to_text(&r.headers),
            body: text.clone(),
            orig_body: r.body.clone(),
            orig_text: text,
        }
    }
    /// Apply the edits back onto a request.
    pub fn apply(&self, r: &mut Req) {
        r.method = self.method.trim().to_ascii_uppercase();
        if let Some((s, h, p, path)) = parse_url(&self.url) {
            r.scheme = s;
            r.host = h;
            r.port = p;
            r.path = path;
        }
        r.headers = parse_headers_text(&self.headers);
        if self.body == self.orig_text {
            r.body = self.orig_body.clone();
        } else {
            remove_header(&mut r.headers, "content-encoding");
            r.body = self.body.clone().into_bytes();
        }
    }
}

impl EditResp {
    pub fn from_resp(r: &Resp) -> Self {
        let text = editable_text(&r.headers, &r.body);
        EditResp {
            status: r.status.to_string(),
            headers: headers_to_text(&r.headers),
            body: text.clone(),
            orig_body: r.body.clone(),
            orig_text: text,
        }
    }
    pub fn blank() -> Self {
        EditResp {
            status: "200".into(),
            headers: "Content-Type: text/plain".into(),
            body: String::new(),
            orig_body: Vec::new(),
            orig_text: String::new(),
        }
    }
    pub fn to_resp(&self) -> Resp {
        let status = self.status.trim().parse::<u16>().unwrap_or(200);
        let mut headers = parse_headers_text(&self.headers);
        let body = if self.body == self.orig_text {
            self.orig_body.clone()
        } else {
            remove_header(&mut headers, "content-encoding");
            self.body.clone().into_bytes()
        };
        Resp {
            status,
            reason: reason_phrase(status).to_string(),
            headers,
            body,
        }
    }
}

fn editable_text(headers: &Headers, body: &[u8]) -> String {
    let decoded = decode_body(headers, body).unwrap_or_else(|_| body.to_vec());
    String::from_utf8_lossy(&decoded).into_owned()
}

#[derive(Clone, Debug)]
pub enum Pause {
    Request(EditReq),
    Response(EditResp),
}

pub enum Decision {
    Continue(EditReq),
    Respond(EditResp),
    ContinueResponse(EditResp),
    Close,
}

#[derive(Clone, Debug)]
pub struct Exchange {
    pub id: u64,
    pub kind: Kind,
    pub started: Instant,
    pub started_unix_ms: u64,
    pub client: String,
    pub source: String,
    pub req: Req,
    pub resp: Option<Resp>,
    pub state: State,
    pub mocked_by: Option<String>,
    pub duration_ms: Option<f64>,
    pub pause: Option<Pause>,
    pub version: u64,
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
    pub const ALL: [MatchKind; 6] = [
        MatchKind::Anything,
        MatchKind::UrlContains,
        MatchKind::UrlExact,
        MatchKind::UrlRegex,
        MatchKind::HostIs,
        MatchKind::PathStarts,
    ];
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

/// Extra "and also" conditions on a rule, mirroring HTTP Toolkit's additional matchers.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(tag = "type")]
pub enum Condition {
    /// Header present (empty value) or its value contains `value` (case-insensitive).
    Header { name: String, value: String },
    /// Query parameter present (empty value) or equal to `value`.
    Query { name: String, value: String },
    BodyContains { text: String },
    BodyRegex { pattern: String },
    /// Request JSON body contains this JSON (subset match).
    JsonBody { json: String },
    Protocol { https: bool },
    Port { port: u16 },
}

impl Condition {
    pub fn all_defaults() -> Vec<Condition> {
        vec![
            Condition::Header { name: "Authorization".into(), value: String::new() },
            Condition::Query { name: "id".into(), value: String::new() },
            Condition::BodyContains { text: String::new() },
            Condition::BodyRegex { pattern: String::new() },
            Condition::JsonBody { json: "{\n  \"key\": \"value\"\n}".into() },
            Condition::Protocol { https: true },
            Condition::Port { port: 443 },
        ]
    }
    pub fn label(&self) -> &'static str {
        match self {
            Condition::Header { .. } => "with header",
            Condition::Query { .. } => "with query parameter",
            Condition::BodyContains { .. } => "with body containing",
            Condition::BodyRegex { .. } => "with body matching regex",
            Condition::JsonBody { .. } => "with JSON body including",
            Condition::Protocol { .. } => "over protocol",
            Condition::Port { .. } => "on port",
        }
    }
    pub fn same_kind(&self, other: &Condition) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
    pub fn summary(&self) -> String {
        match self {
            Condition::Header { name, value } if value.trim().is_empty() => format!("header {name}"),
            Condition::Header { name, value } => format!("{name}: *{value}*"),
            Condition::Query { name, value } if value.trim().is_empty() => format!("?{name}"),
            Condition::Query { name, value } => format!("?{name}={value}"),
            Condition::BodyContains { text } => format!("body has \"{text}\""),
            Condition::BodyRegex { pattern } => format!("body ~ /{pattern}/"),
            Condition::JsonBody { .. } => "JSON body".into(),
            Condition::Protocol { https } => if *https { "HTTPS".into() } else { "HTTP".into() },
            Condition::Port { port } => format!("port {port}"),
        }
    }
    /// Problem with the condition's own settings, if any (bad regex / JSON / empty name).
    pub fn problem(&self) -> Option<String> {
        match self {
            Condition::Header { name, .. } | Condition::Query { name, .. } if name.trim().is_empty() => {
                Some("Name is empty".into())
            }
            Condition::BodyRegex { pattern } => regex::Regex::new(pattern.trim())
                .err()
                .map(|e| format!("Invalid regex: {}", short_regex_error(&e))),
            Condition::JsonBody { json } => serde_json::from_str::<serde_json::Value>(json.trim())
                .err()
                .map(|e| format!("Invalid JSON: {e}")),
            _ => None,
        }
    }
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
            Condition::Protocol { https } => {
                let s = req.scheme.to_ascii_lowercase();
                (s == "https" || s == "wss") == *https
            }
            Condition::Port { port } => req.port == *port,
        }
    }
}

/// The regex crate's errors span several lines (pattern, caret, message); keep the message.
pub fn short_regex_error(e: &regex::Error) -> String {
    let t = e.to_string();
    t.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().trim_start_matches("error:").trim().to_string())
        .unwrap_or(t)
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

/// Apply header edits written one per line: `Name: value` sets (replacing), `-Name` removes.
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

/// Find/replace in a (decoded) body. Returns the new body when something changed.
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
    /// Reply with the contents of a file on disk (read fresh on every request).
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
        /// `Name: value` to set, `-Name` to remove; one per line.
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

impl Action {
    pub fn all_defaults() -> Vec<Action> {
        vec![
            Action::Passthrough,
            Action::Respond {
                status: 200,
                headers: "Content-Type: application/json".into(),
                body: "{\n  \"hello\": \"world\"\n}".into(),
            },
            Action::RespondFile {
                status: 200,
                headers: "Content-Type: application/json".into(),
                path: String::new(),
            },
            Action::Transform {
                req_json_patch: String::new(),
                resp_status: 0,
                resp_json_patch: String::new(),
                req_headers: String::new(),
                req_find: String::new(),
                req_replace: String::new(),
                req_regex: false,
                resp_headers: "X-Modified-By: ReqScope".into(),
                resp_find: String::new(),
                resp_replace: String::new(),
                resp_regex: false,
            },
            Action::Forward {
                target: "https://example.com".into(),
            },
            Action::Delay { ms: 2000 },
            Action::PauseRequest,
            Action::PauseResponse,
            Action::PauseBoth,
            Action::Close,
            Action::Timeout,
        ]
    }
    pub fn label(&self) -> &'static str {
        match self {
            Action::Passthrough => "Pass it through to the real server",
            Action::Respond { .. } => "Reply with a fixed response",
            Action::RespondFile { .. } => "Reply with a file from disk",
            Action::Transform { .. } => "Transform the request and/or response",
            Action::Forward { .. } => "Forward it to a different host",
            Action::Delay { .. } => "Wait, then pass it through",
            Action::PauseRequest => "Pause the request so I can edit it",
            Action::PauseResponse => "Pause the response so I can edit it",
            Action::PauseBoth => "Pause both request and response",
            Action::Close => "Close the connection",
            Action::Timeout => "Never reply (time out)",
        }
    }
    pub fn same_kind(&self, other: &Action) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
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
    /// Legacy single JSON-body matcher; `normalize()` moves it into `conditions`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub json_body_match: String,
    #[serde(default)]
    pub conditions: Vec<Condition>,
    pub action: Action,
}

pub const METHODS: [&str; 9] = [
    "ANY", "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "CONNECT",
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

/// Apply an RFC 6902 JSON Patch array (`add`, `replace`, `remove`) onto `doc`.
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

    /// Move the legacy `json_body_match` field into `conditions`.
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
    pub fn example() -> Rule {
        Rule {
            id: 1,
            enabled: false,
            title: "Example: fake a JSON reply".into(),
            method: "GET".into(),
            kind: MatchKind::UrlContains,
            pattern: "/api/hello".into(),
            websocket: false,
            json_body_match: String::new(),
            conditions: Vec::new(),
            action: Action::Respond {
                status: 200,
                headers: "Content-Type: application/json".into(),
                body: "{\n  \"message\": \"Hello from a mock rule\"\n}".into(),
            },
        }
    }
}

/// Import rules from either ReqScope JSON array or HTTP Toolkit `.htkrules` export.
pub fn parse_rules_file(text: &str, mut next_id: u64) -> Result<Vec<Rule>, String> {
    let clean = text.trim_start_matches('\u{feff}').trim();
    let root: serde_json::Value =
        serde_json::from_str(clean).map_err(|e| format!("Invalid rules JSON: {e}"))?;

    // Native ReqScope Vec<Rule> format
    if root.is_array() {
        let mut rules: Vec<Rule> =
            serde_json::from_value(root).map_err(|e| format!("Invalid rule list: {e}"))?;
        for r in &mut rules {
            r.id = next_id;
            next_id += 1;
        }
        return Ok(rules);
    }

    // HTTP Toolkit .htkrules format: { "items": [...] }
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
        // Skip HTTP Toolkit's built-in default rules group
        if item_id == "default-group" || item_id.starts_with("default-") {
            continue;
        }
        // Nested user group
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
                    "method" => {
                        method = htk_method_name(m);
                    }
                    "regex-path" => {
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
                        if p.contains("://") {
                            kind = MatchKind::UrlExact;
                        } else {
                            kind = MatchKind::UrlContains;
                        }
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
                    "json-body-matching" => {
                        if let Some(body) = m.get("body") {
                            json_body_match =
                                serde_json::to_string(body).unwrap_or_default();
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
                    "raw-body-includes" | "raw-body" => {
                        let text = m.get("content").and_then(|v| v.as_str()).unwrap_or("");
                        conditions.push(Condition::BodyContains { text: text.into() });
                    }
                    "raw-body-regexp" => {
                        let pattern = m
                            .get("regexString")
                            .or_else(|| m.get("regexSource"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        conditions.push(Condition::BodyRegex { pattern: pattern.into() });
                    }
                    "json-body" => {
                        if let Some(body) = m.get("body") {
                            conditions.push(Condition::JsonBody {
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
                    "hostname" => {
                        kind = MatchKind::HostIs;
                        pattern = m
                            .get("hostname")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                    }
                    "regex-url" => {
                        let src = m
                            .get("regexSource")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .replace("\\/", "/");
                        let flags = m.get("regexFlags").and_then(|v| v.as_str()).unwrap_or("");
                        kind = MatchKind::UrlRegex;
                        pattern = if flags.contains('i') { format!("(?i){src}") } else { src };
                    }
                    "wildcard" => {}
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

/// First `matchReplaceBody` pair: `[[matcher, replacement]]`, matcher = string or regex object.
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
            let flags = obj.get("flags").or_else(|| obj.get("regexFlags")).and_then(|v| v.as_str()).unwrap_or("");
            let src = if flags.contains('i') { format!("(?i){src}") } else { src };
            (src, repl, true)
        }
        None => Default::default(),
    }
}

fn htk_headers_obj(text: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut m = serde_json::Map::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(name) = line.strip_prefix('-') {
            m.insert(name.trim().trim_end_matches(':').trim().to_ascii_lowercase(), serde_json::Value::Null);
        } else if let Some((k, v)) = line.split_once(':') {
            m.insert(k.trim().to_ascii_lowercase(), serde_json::Value::String(v.trim().into()));
        }
    }
    m
}

fn htk_transform_part(
    json_patch: &str,
    headers: &str,
    find: &str,
    replace: &str,
    regex: bool,
) -> serde_json::Map<String, serde_json::Value> {
    let mut t = serde_json::Map::new();
    if let Ok(p) = serde_json::from_str::<serde_json::Value>(json_patch.trim()) {
        t.insert("patchJsonBody".into(), p);
    }
    let h = htk_headers_obj(headers);
    if !h.is_empty() {
        t.insert("updateHeaders".into(), serde_json::Value::Object(h));
    }
    if !find.is_empty() {
        let matcher = if regex {
            serde_json::json!({"regexSource": find, "flags": "g"})
        } else {
            serde_json::Value::String(find.into())
        };
        t.insert("matchReplaceBody".into(), serde_json::json!([[matcher, replace]]));
    }
    t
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

/// Export ReqScope rules into `.htkrules`-compatible JSON structure.
pub fn export_htkrules(rules: &[Rule]) -> serde_json::Value {
    let items: Vec<serde_json::Value> = rules
        .iter()
        .map(|r| {
            let mut matchers = Vec::new();
            if r.websocket {
                matchers.push(serde_json::json!({"type": "wildcard", "uiType": "ws-wildcard"}));
            } else {
                if r.method != "ANY" {
                    let code = match r.method.as_str() {
                        "GET" => 0,
                        "POST" => 1,
                        "PUT" => 2,
                        "DELETE" => 3,
                        "PATCH" => 4,
                        "HEAD" => 5,
                        "OPTIONS" => 6,
                        _ => 0,
                    };
                    matchers.push(serde_json::json!({
                        "type": "method",
                        "method": code,
                        "uiType": r.method
                    }));
                }
                match r.kind {
                    MatchKind::Anything => {
                        matchers.push(serde_json::json!({"type": "wildcard"}));
                    }
                    MatchKind::UrlRegex => {
                        matchers.push(serde_json::json!({
                            "type": "regex-path",
                            "regexSource": r.pattern,
                            "regexFlags": ""
                        }));
                    }
                    MatchKind::UrlExact | MatchKind::UrlContains => {
                        matchers.push(serde_json::json!({
                            "type": "simple-path",
                            "path": r.pattern
                        }));
                    }
                    MatchKind::HostIs => {
                        matchers.push(serde_json::json!({
                            "type": "host",
                            "host": r.pattern
                        }));
                    }
                    MatchKind::PathStarts => {
                        matchers.push(serde_json::json!({
                            "type": "regex-path",
                            "regexSource": format!("^https?://[^/]+{}.*", regex::escape(&r.pattern)),
                            "regexFlags": ""
                        }));
                    }
                }
                if let Ok(body_val) = serde_json::from_str::<serde_json::Value>(r.json_body_match.trim()) {
                    matchers.push(serde_json::json!({
                        "type": "json-body-matching",
                        "body": body_val
                    }));
                }
                for c in &r.conditions {
                    let m = match c {
                        Condition::Header { name, value } => serde_json::json!({
                            "type": "header", "headers": {name.to_ascii_lowercase(): value}
                        }),
                        Condition::Query { name, value } => serde_json::json!({
                            "type": "query", "queryObject": {name: value}
                        }),
                        Condition::BodyContains { text } => serde_json::json!({
                            "type": "raw-body-includes", "content": text
                        }),
                        Condition::BodyRegex { pattern } => serde_json::json!({
                            "type": "raw-body-regexp", "regexString": pattern
                        }),
                        Condition::JsonBody { json } => match serde_json::from_str::<serde_json::Value>(json.trim()) {
                            Ok(b) => serde_json::json!({"type": "json-body-matching", "body": b}),
                            Err(_) => continue,
                        },
                        Condition::Protocol { https } => serde_json::json!({
                            "type": "protocol", "protocol": if *https { "https" } else { "http" }
                        }),
                        Condition::Port { port } => serde_json::json!({
                            "type": "port", "port": port.to_string()
                        }),
                    };
                    matchers.push(m);
                }
            }
            let step = match &r.action {
                Action::Passthrough => serde_json::json!({"type": "passthrough"}),
                Action::Close => serde_json::json!({"type": "close-connection"}),
                Action::Timeout => serde_json::json!({"type": "timeout"}),
                Action::Delay { ms } => serde_json::json!({"type": "delay", "delayMs": ms}),
                Action::PauseRequest => serde_json::json!({"type": "passthrough", "uiType": "request-breakpoint"}),
                Action::PauseResponse => serde_json::json!({"type": "passthrough", "uiType": "response-breakpoint"}),
                Action::PauseBoth => serde_json::json!({"type": "passthrough", "uiType": "req-res-breakpoint"}),
                Action::Forward { target } => serde_json::json!({"type": "forward-to-location", "forwardingTo": target}),
                Action::Respond { status, headers, body } => {
                    let mut hmap = serde_json::Map::new();
                    for (k, v) in parse_headers_text(headers) {
                        hmap.insert(k.to_ascii_lowercase(), serde_json::Value::String(v));
                    }
                    serde_json::json!({
                        "type": "simple",
                        "status": status,
                        "headers": hmap,
                        "data": body
                    })
                }
                Action::RespondFile { status, headers, path } => serde_json::json!({
                    "type": "file",
                    "status": status,
                    "headers": htk_headers_obj(headers),
                    "filePath": path
                }),
                Action::Transform {
                    req_json_patch,
                    resp_status,
                    resp_json_patch,
                    req_headers,
                    req_find,
                    req_replace,
                    req_regex,
                    resp_headers,
                    resp_find,
                    resp_replace,
                    resp_regex,
                } => {
                    let mut obj = serde_json::Map::new();
                    obj.insert("type".into(), serde_json::json!("passthrough"));
                    obj.insert("uiType".into(), serde_json::json!("req-res-transformer"));
                    let treq = htk_transform_part(req_json_patch, req_headers, req_find, req_replace, *req_regex);
                    if !treq.is_empty() {
                        obj.insert("transformRequest".into(), serde_json::Value::Object(treq));
                    }
                    let mut tr = htk_transform_part(resp_json_patch, resp_headers, resp_find, resp_replace, *resp_regex);
                    if *resp_status >= 100 {
                        tr.insert("replaceStatus".into(), serde_json::json!(resp_status));
                    }
                    if !tr.is_empty() {
                        obj.insert("transformResponse".into(), serde_json::Value::Object(tr));
                    }
                    serde_json::Value::Object(obj)
                }
            };
            let mut item = serde_json::json!({
                "id": format!("reqscope-{}", r.id),
                "type": if r.websocket { "websocket" } else { "http" },
                "activated": r.enabled,
                "matchers": matchers,
                "steps": [step],
                "completionChecker": {"type": "always"}
            });
            if !r.title.trim().is_empty() {
                item["title"] = serde_json::Value::String(r.title.clone());
            }
            item
        })
        .collect();
    serde_json::json!({
        "id": "root",
        "title": "ReqScope Rules",
        "isRoot": true,
        "items": items
    })
}

// ---------------------------------------------------------------- settings

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Settings {
    pub port: u16,
    pub listen_all: bool,
    pub dark: bool,
    pub ignore_upstream_tls: bool,
    pub ca_cert_path: String,
    pub ca_key_path: String,
    /// Forward outgoing traffic through another HTTP proxy, e.g. `http://user:pass@proxy:3128`.
    pub upstream_proxy: String,
    /// Comma-separated hosts that skip the upstream proxy (`*.corp`, `.local` also work).
    pub upstream_bypass: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            port: 8000,
            listen_all: false,
            dark: true,
            ignore_upstream_tls: false,
            ca_cert_path: String::new(),
            ca_key_path: String::new(),
            upstream_proxy: String::new(),
            upstream_bypass: "localhost, 127.0.0.1, ::1".into(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProxyStatus {
    pub port: Option<u16>,
    pub error: Option<String>,
}

// ---------------------------------------------------------------- shared

pub struct Shared {
    pub exchanges: Mutex<Vec<Exchange>>,
    next_id: AtomicU64,
    pub rules: RwLock<Vec<Rule>>,
    /// Rule id -> (times matched, last match unix ms), for the Modify page.
    pub rule_hits: Mutex<HashMap<u64, (u64, u64)>>,
    pub settings: RwLock<Settings>,
    pub breakpoints: Mutex<HashMap<u64, oneshot::Sender<Decision>>>,
    pub capture_paused: AtomicBool,
    pub status: Mutex<ProxyStatus>,
    pub notices: Mutex<Vec<String>>,
    pub ca: RwLock<Result<Arc<crate::certs::Ca>, String>>,
    pub tls_secure: Arc<rustls::ClientConfig>,
    pub tls_insecure: Arc<rustls::ClientConfig>,
    pub data_dir: PathBuf,
    ctx: OnceLock<egui::Context>,
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
        })
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join(APP_NAME);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn export_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    if let Some(h) = home {
        for sub in ["Downloads", "Documents"] {
            let d = h.join(sub);
            if d.is_dir() {
                return d;
            }
        }
        return h;
    }
    data_dir()
}

impl Shared {
    pub fn new() -> Shared {
        let dir = data_dir();
        let settings: Settings = std::fs::read_to_string(dir.join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();
        let rules: Vec<Rule> = std::fs::read_to_string(dir.join("rules.json"))
            .ok()
            .and_then(|s| parse_rules_file(&s, 1).ok())
            .unwrap_or_else(|| vec![Rule::example()]);
        let ca = crate::certs::Ca::load_or_create(
            &dir,
            &settings.ca_cert_path,
            &settings.ca_key_path,
        );
        let (secure, insecure) = crate::certs::client_configs();
        Shared {
            exchanges: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            rules: RwLock::new(rules),
            rule_hits: Mutex::new(HashMap::new()),
            settings: RwLock::new(settings),
            breakpoints: Mutex::new(HashMap::new()),
            capture_paused: AtomicBool::new(false),
            status: Mutex::new(ProxyStatus::default()),
            notices: Mutex::new(Vec::new()),
            ca: RwLock::new(ca),
            tls_secure: secure,
            tls_insecure: insecure,
            data_dir: dir,
            ctx: OnceLock::new(),
        }
    }

    pub fn set_ctx(&self, ctx: egui::Context) {
        let _ = self.ctx.set(ctx);
    }

    pub fn repaint(&self) {
        if let Some(c) = self.ctx.get() {
            c.request_repaint();
        }
    }

    pub fn notice(&self, msg: impl Into<String>) {
        self.notices.lock().unwrap().push(msg.into());
        self.repaint();
    }

    pub fn proxy_port(&self) -> Option<u16> {
        self.status.lock().unwrap().port
    }

    pub fn capturing(&self) -> bool {
        !self.capture_paused.load(Ordering::Relaxed)
    }

    pub fn add_exchange(&self, kind: Kind, req: &Req, client: String, source: String) -> u64 {
        let mut xs = self.exchanges.lock().unwrap();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        xs.push(Exchange {
            id,
            kind,
            started: Instant::now(),
            started_unix_ms: now_unix_ms(),
            client,
            source,
            req: req.clone(),
            resp: None,
            state: State::Pending,
            mocked_by: None,
            duration_ms: None,
            pause: None,
            version: 0,
        });
        drop(xs);
        self.repaint();
        id
    }

    pub fn update(&self, id: u64, f: impl FnOnce(&mut Exchange)) {
        let mut xs = self.exchanges.lock().unwrap();
        if let Ok(i) = xs.binary_search_by_key(&id, |x| x.id) {
            f(&mut xs[i]);
            xs[i].version += 1;
        }
        drop(xs);
        self.repaint();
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
        let r = self
            .rules
            .read()
            .unwrap()
            .iter()
            .find(|r| r.matches(req, false))
            .cloned();
        self.count_hit(r.as_ref());
        r
    }

    pub fn match_rule_ws(&self, req: &Req) -> Option<Rule> {
        let r = self
            .rules
            .read()
            .unwrap()
            .iter()
            .find(|r| r.matches(req, true))
            .cloned();
        self.count_hit(r.as_ref());
        r
    }

    fn count_hit(&self, r: Option<&Rule>) {
        if let Some(r) = r {
            let mut h = self.rule_hits.lock().unwrap();
            let e = h.entry(r.id).or_insert((0, 0));
            e.0 += 1;
            e.1 = now_unix_ms();
        }
    }

    pub fn decide(&self, id: u64, d: Decision) {
        if let Some(tx) = self.breakpoints.lock().unwrap().remove(&id) {
            let _ = tx.send(d);
        }
    }

    pub fn save_rules(&self) {
        let rules = self.rules.read().unwrap().clone();
        if let Ok(s) = serde_json::to_string_pretty(&rules) {
            let _ = std::fs::write(self.data_dir.join("rules.json"), s);
        }
    }

    pub fn save_settings(&self) {
        let s = self.settings.read().unwrap().clone();
        if let Ok(s) = serde_json::to_string_pretty(&s) {
            let _ = std::fs::write(self.data_dir.join("settings.json"), s);
        }
    }

    pub fn cert_path(&self) -> Option<PathBuf> {
        self.ca.read().unwrap().as_ref().ok().map(|c| c.cert_path.clone())
    }

    pub fn spki_fingerprint(&self) -> Option<String> {
        self.ca
            .read()
            .unwrap()
            .as_ref()
            .ok()
            .map(|c| c.spki_fingerprint.clone())
    }

    pub fn reload_ca(&self) -> Result<(), String> {
        let (cc, ck) = {
            let s = self.settings.read().unwrap();
            (s.ca_cert_path.clone(), s.ca_key_path.clone())
        };
        let next = crate::certs::Ca::load_or_create(&self.data_dir, &cc, &ck);
        let res = next.as_ref().map(|_| ()).map_err(|e| e.clone());
        *self.ca.write().unwrap() = next;
        self.repaint();
        res
    }
}

// ---------------------------------------------------------------- bodies

pub fn decode_body(headers: &[(String, String)], body: &[u8]) -> Result<Vec<u8>, String> {
    let enc = header(headers, "content-encoding")
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut data = body.to_vec();
    if enc.is_empty() || body.is_empty() {
        return Ok(data);
    }
    // Encodings are listed in the order they were applied; undo in reverse.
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

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum BodyMode {
    Auto,
    Text,
    Hex,
}

#[derive(Clone, Debug)]
pub struct BodyView {
    pub text: String,
    pub kind: &'static str,
    pub note: Option<String>,
    pub raw_len: usize,
    pub decoded_len: usize,
}

const MAX_TEXT: usize = 300_000;
const MAX_HEX: usize = 32 * 1024;

pub fn render_body(headers: &[(String, String)], body: &[u8], mode: BodyMode) -> BodyView {
    let (data, mut note) = match decode_body(headers, body) {
        Ok(d) => (d, None),
        Err(e) => (body.to_vec(), Some(format!("Showing raw bytes ({e})"))),
    };
    let ct = header(headers, "content-type").unwrap_or("").to_ascii_lowercase();
    let is_utf8 = std::str::from_utf8(&data).is_ok();
    let looks_binary = !is_utf8
        || data
            .iter()
            .take(4096)
            .filter(|b| **b < 9 || (**b > 13 && **b < 32))
            .count()
            > 8;
    let effective = match mode {
        BodyMode::Auto if looks_binary => BodyMode::Hex,
        m => m,
    };
    let (mut text, kind) = match effective {
        BodyMode::Hex => (hex_dump(&data, MAX_HEX), "hex"),
        BodyMode::Text => (String::from_utf8_lossy(&data).into_owned(), "text"),
        BodyMode::Auto => {
            let s = String::from_utf8_lossy(&data);
            let trimmed = s.trim_start();
            if ct.contains("json") || trimmed.starts_with('{') || trimmed.starts_with('[') {
                match serde_json::from_slice::<serde_json::Value>(&data) {
                    Ok(v) => (
                        serde_json::to_string_pretty(&v).unwrap_or_else(|_| s.to_string()),
                        "json",
                    ),
                    Err(_) => (s.into_owned(), "text"),
                }
            } else if ct.contains("html") {
                (s.into_owned(), "html")
            } else if ct.contains("xml") {
                (s.into_owned(), "xml")
            } else if ct.contains("javascript") {
                (s.into_owned(), "javascript")
            } else if ct.contains("css") {
                (s.into_owned(), "css")
            } else {
                (s.into_owned(), "text")
            }
        }
    };
    if effective == BodyMode::Hex && data.len() > MAX_HEX {
        note = Some(format!(
            "Showing the first {} KB of {} KB",
            MAX_HEX / 1024,
            data.len() / 1024
        ));
    }
    if text.len() > MAX_TEXT {
        let mut cut = MAX_TEXT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        note = Some("Body is long: showing the first 300 KB. Save it to see all of it.".into());
    }
    BodyView {
        text,
        kind,
        note,
        raw_len: body.len(),
        decoded_len: data.len(),
    }
}

pub fn hex_dump(data: &[u8], max: usize) -> String {
    let mut out = String::new();
    for (i, chunk) in data.iter().take(max).collect::<Vec<_>>().chunks(16).enumerate() {
        out.push_str(&format!("{:08x}  ", i * 16));
        for j in 0..16 {
            if let Some(b) = chunk.get(j) {
                out.push_str(&format!("{:02x} ", b));
            } else {
                out.push_str("   ");
            }
            if j == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for b in chunk {
            let c = **b;
            out.push(if (32..127).contains(&c) { c as char } else { '.' });
        }
        out.push_str("|\n");
    }
    out
}

pub fn human_size(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / 1024.0 / 1024.0)
    }
}

pub fn human_ms(ms: f64) -> String {
    if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.2} s", ms / 1000.0)
    }
}

// ---------------------------------------------------------------- categories

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Category {
    Html,
    Script,
    Css,
    Image,
    Data,
    Font,
    Media,
    Mutation,
    Other,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Html => "HTML",
            Category::Script => "Script",
            Category::Css => "CSS",
            Category::Image => "Image",
            Category::Data => "Data",
            Category::Font => "Font",
            Category::Media => "Media",
            Category::Mutation => "Change",
            Category::Other => "Other",
        }
    }
}

pub fn category(x: &Exchange) -> Category {
    let ct = x
        .resp
        .as_ref()
        .and_then(|r| header(&r.headers, "content-type"))
        .unwrap_or("")
        .to_ascii_lowercase();
    if ct.contains("html") {
        return Category::Html;
    }
    if ct.contains("javascript") || ct.contains("ecmascript") || ct.contains("wasm") {
        return Category::Script;
    }
    if ct.contains("css") {
        return Category::Css;
    }
    if ct.starts_with("image/") {
        return Category::Image;
    }
    if ct.contains("font") {
        return Category::Font;
    }
    if ct.starts_with("audio/") || ct.starts_with("video/") {
        return Category::Media;
    }
    if ct.contains("json") || ct.contains("xml") || ct.contains("protobuf") || ct.contains("grpc") {
        return Category::Data;
    }
    let path = x.req.path.split('?').next().unwrap_or("").to_ascii_lowercase();
    let ext = path.rsplit('.').next().unwrap_or("");
    match ext {
        "html" | "htm" => Category::Html,
        "js" | "mjs" | "wasm" => Category::Script,
        "css" => Category::Css,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "avif" => Category::Image,
        "woff" | "woff2" | "ttf" | "otf" => Category::Font,
        "mp4" | "webm" | "mp3" | "ogg" | "m3u8" => Category::Media,
        "json" | "xml" => Category::Data,
        _ => {
            if matches!(x.req.method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
                Category::Mutation
            } else {
                Category::Other
            }
        }
    }
}

// ---------------------------------------------------------------- exports

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn to_curl(r: &Req) -> String {
    let mut s = String::from("curl");
    if r.method != "GET" {
        s.push_str(&format!(" -X {}", r.method));
    }
    s.push(' ');
    s.push_str(&shell_quote(&r.url()));
    for (k, v) in &r.headers {
        let lk = k.to_ascii_lowercase();
        if lk == "content-length" || lk == "host" || lk == "proxy-connection" {
            continue;
        }
        s.push_str(" \\\n  -H ");
        s.push_str(&shell_quote(&format!("{k}: {v}")));
    }
    if header(&r.headers, "accept-encoding").is_some() {
        s.push_str(" \\\n  --compressed");
    }
    if !r.body.is_empty() {
        s.push_str(" \\\n  --data-raw ");
        s.push_str(&shell_quote(&String::from_utf8_lossy(&r.body)));
    }
    s
}

fn har_headers(h: &Headers) -> serde_json::Value {
    serde_json::Value::Array(
        h.iter()
            .map(|(k, v)| serde_json::json!({ "name": k, "value": v }))
            .collect(),
    )
}

fn iso_time(ms: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(ms as i128 * 1_000_000)
        .ok()
        .and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok())
        .unwrap_or_default()
}

pub fn to_har(xs: &[Exchange]) -> serde_json::Value {
    use base64::Engine;
    let entries: Vec<serde_json::Value> = xs
        .iter()
        .filter(|x| x.kind != Kind::TlsFailure)
        .map(|x| {
            let r = &x.req;
            let query: Vec<serde_json::Value> = r
                .path
                .split_once('?')
                .map(|(_, q)| {
                    q.split('&')
                        .filter(|p| !p.is_empty())
                        .map(|p| {
                            let (k, v) = p.split_once('=').unwrap_or((p, ""));
                            serde_json::json!({ "name": k, "value": v })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut request = serde_json::json!({
                "method": r.method,
                "url": r.url(),
                "httpVersion": "HTTP/1.1",
                "headers": har_headers(&r.headers),
                "queryString": query,
                "cookies": [],
                "headersSize": -1,
                "bodySize": r.body.len(),
            });
            if !r.body.is_empty() {
                request["postData"] = serde_json::json!({
                    "mimeType": header(&r.headers, "content-type").unwrap_or(""),
                    "text": String::from_utf8_lossy(&r.body),
                });
            }
            let response = match &x.resp {
                Some(p) => {
                    let decoded = decode_body(&p.headers, &p.body).unwrap_or_else(|_| p.body.clone());
                    let mut content = serde_json::json!({
                        "size": decoded.len(),
                        "mimeType": header(&p.headers, "content-type").unwrap_or(""),
                    });
                    match std::str::from_utf8(&decoded) {
                        Ok(t) => content["text"] = serde_json::json!(t),
                        Err(_) => {
                            content["text"] = serde_json::json!(
                                base64::engine::general_purpose::STANDARD.encode(&decoded)
                            );
                            content["encoding"] = serde_json::json!("base64");
                        }
                    }
                    serde_json::json!({
                        "status": p.status,
                        "statusText": p.reason,
                        "httpVersion": "HTTP/1.1",
                        "headers": har_headers(&p.headers),
                        "cookies": [],
                        "content": content,
                        "redirectURL": header(&p.headers, "location").unwrap_or(""),
                        "headersSize": -1,
                        "bodySize": p.body.len(),
                    })
                }
                None => serde_json::json!({
                    "status": 0, "statusText": "", "httpVersion": "HTTP/1.1",
                    "headers": [], "cookies": [], "content": { "size": 0, "mimeType": "" },
                    "redirectURL": "", "headersSize": -1, "bodySize": -1,
                    "_error": match &x.state { State::Failed(e) => e.clone(), _ => "No response".into() },
                }),
            };
            let t = x.duration_ms.unwrap_or(0.0);
            serde_json::json!({
                "startedDateTime": iso_time(x.started_unix_ms),
                "time": t,
                "request": request,
                "response": response,
                "cache": {},
                "timings": { "send": 0, "wait": t, "receive": 0 },
            })
        })
        .collect();
    serde_json::json!({
        "log": {
            "version": "1.2",
            "creator": { "name": APP_NAME, "version": env!("CARGO_PKG_VERSION") },
            "entries": entries,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(method: &str, url: &str, headers: &[(&str, &str)], body: &str) -> Req {
        let (scheme, host, port, path) = parse_url(url).unwrap();
        Req {
            method: method.into(),
            scheme,
            host,
            port,
            path,
            headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn rule_with(conds: Vec<Condition>) -> Rule {
        let mut r = Rule::example();
        r.enabled = true;
        r.method = "ANY".into();
        r.kind = MatchKind::Anything;
        r.conditions = conds;
        r
    }

    #[test]
    fn conditions_match() {
        let q = req("POST", "https://api.x.com/a?id=7&name=J%20D", &[("Authorization", "Bearer abc")], r#"{"user":{"id":5},"x":1}"#);
        let ok = |c: Condition| rule_with(vec![c]).matches(&q, false);
        assert!(ok(Condition::Header { name: "authorization".into(), value: "".into() }));
        assert!(ok(Condition::Header { name: "Authorization".into(), value: "bearer".into() }));
        assert!(!ok(Condition::Header { name: "Cookie".into(), value: "".into() }));
        assert!(ok(Condition::Query { name: "id".into(), value: "7".into() }));
        assert!(ok(Condition::Query { name: "name".into(), value: "J D".into() }));
        assert!(!ok(Condition::Query { name: "id".into(), value: "8".into() }));
        assert!(ok(Condition::BodyContains { text: "\"x\":1".into() }));
        assert!(ok(Condition::BodyRegex { pattern: r#""id":\s*\d"#.into() }));
        assert!(ok(Condition::JsonBody { json: r#"{"user":{"id":5}}"#.into() }));
        assert!(!ok(Condition::JsonBody { json: r#"{"user":{"id":6}}"#.into() }));
        assert!(ok(Condition::Protocol { https: true }));
        assert!(ok(Condition::Port { port: 443 }));
        assert!(!ok(Condition::Port { port: 80 }));
        // all conditions must hold
        assert!(!rule_with(vec![
            Condition::Port { port: 443 },
            Condition::Protocol { https: false },
        ])
        .matches(&q, false));
    }

    #[test]
    fn header_edits_and_find_replace() {
        let mut h: Headers = vec![("Cookie".into(), "a=1".into()), ("X-A".into(), "1".into())];
        assert!(apply_header_edits(&mut h, "X-A: 2\n-cookie\nX-New: yes"));
        assert_eq!(header(&h, "x-a"), Some("2"));
        assert_eq!(header(&h, "cookie"), None);
        assert_eq!(header(&h, "x-new"), Some("yes"));
        let out = find_replace_body(&h, b"hello world", "world", "there", false).unwrap();
        assert_eq!(out.as_deref(), Some(&b"hello there"[..]));
        let out = find_replace_body(&h, b"id=12 id=34", r"id=(\d+)", "n=$1", true).unwrap();
        assert_eq!(out.as_deref(), Some(&b"n=12 n=34"[..]));
        assert_eq!(find_replace_body(&h, b"abc", "zzz", "y", false).unwrap(), None);
        assert!(find_replace_body(&h, b"abc", "(", "y", true).is_err());
    }

    #[test]
    fn legacy_json_body_match_is_migrated() {
        let mut r = Rule::example();
        r.json_body_match = r#"{"a":1}"#.into();
        r.normalize();
        assert!(r.json_body_match.is_empty());
        assert!(matches!(&r.conditions[0], Condition::JsonBody { json } if json == r#"{"a":1}"#));
    }

    #[test]
    fn htkrules_round_trip_keeps_new_features() {
        let mut r = rule_with(vec![
            Condition::Header { name: "X-Debug".into(), value: "1".into() },
            Condition::Query { name: "id".into(), value: "7".into() },
            Condition::BodyContains { text: "needle".into() },
            Condition::Protocol { https: true },
            Condition::Port { port: 8443 },
        ]);
        r.title = "T".into();
        r.action = Action::Transform {
            req_json_patch: String::new(),
            resp_status: 418,
            resp_json_patch: String::new(),
            req_headers: "Authorization: Bearer x".into(),
            req_find: String::new(),
            req_replace: String::new(),
            req_regex: false,
            resp_headers: "X-Y: z".into(),
            resp_find: r"a(\d)".into(),
            resp_replace: "b$1".into(),
            resp_regex: true,
        };
        let mut f = Rule::example();
        f.action = Action::RespondFile { status: 201, headers: "X-F: 1".into(), path: r"C:\x\y.json".into() };
        let text = serde_json::to_string(&export_htkrules(&[r.clone(), f.clone()])).unwrap();
        let back = parse_rules_file(&text, 1).unwrap();
        assert_eq!(back.len(), 2);
        // Header names come back lower-cased (HTTP Toolkit's convention); matching ignores case.
        let mut expect = r.conditions.clone();
        if let Condition::Header { name, .. } = &mut expect[0] {
            *name = name.to_ascii_lowercase();
        }
        assert_eq!(back[0].conditions, expect);
        match (&back[0].action, &r.action) {
            (Action::Transform { resp_status: a, req_headers: b, resp_headers: c, resp_find: d, resp_replace: e, resp_regex: g, .. },
             Action::Transform { resp_status: a2, req_headers: b2, resp_headers: c2, resp_find: d2, resp_replace: e2, resp_regex: g2, .. }) => {
                assert_eq!((a, g), (a2, g2));
                assert_eq!(b.to_ascii_lowercase(), b2.to_ascii_lowercase());
                assert_eq!(c.to_ascii_lowercase(), c2.to_ascii_lowercase());
                assert_eq!((d, e), (d2, e2));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(&back[1].action, Action::RespondFile { status: 201, path, .. } if path == r"C:\x\y.json"));
    }

    #[test]
    fn import_htkrules_and_apply_json_patch() {
        let sample = r#"{
          "id": "root",
          "isRoot": true,
          "items": [
            {
              "id": "r1",
              "type": "http",
              "activated": true,
              "matchers": [
                {"method": 1, "type": "method", "uiType": "POST"},
                {"type": "regex-path", "regexSource": "https:\\/\\/api.example.com\\/v1\\/check.*", "regexFlags": ""}
              ],
              "steps": [{"uiType": "response-breakpoint", "type": "passthrough"}]
            },
            {
              "id": "r2",
              "type": "http",
              "title": "Sample - IOS",
              "activated": true,
              "matchers": [
                {"method": 1, "type": "method", "uiType": "POST"},
                {"type": "regex-path", "regexSource": "https:\\/\\/api.example.com\\/v6\\/submit?.*", "regexFlags": ""},
                {"body": {"user_id": "12345"}, "type": "json-body-matching"}
              ],
              "steps": [{
                "uiType": "req-res-transformer",
                "transformRequest": {
                  "patchJsonBody": [
                    {"op": "replace", "path": "/device", "value": "ios"},
                    {"op": "replace", "path": "/flag", "value": false},
                    {"op": "remove", "path": "/extra"}
                  ]
                },
                "transformResponse": {"replaceStatus": 201}
              }]
            },
            {
              "id": "ws1",
              "type": "websocket",
              "activated": true,
              "matchers": [{"type": "wildcard", "uiType": "ws-wildcard"}],
              "steps": [{"type": "close-connection"}]
            },
            {
              "id": "default-group",
              "title": "Default rules",
              "items": [
                {"id": "default-wildcard", "type": "http", "activated": true, "matchers": [{"type": "wildcard"}], "steps": [{"type": "passthrough"}]}
              ]
            }
          ]
        }"#;

        let rules = parse_rules_file(sample, 1).expect("parse htkrules");
        assert_eq!(rules.len(), 3, "default-group should be skipped");
        assert_eq!(rules[0].action, Action::PauseResponse);
        assert_eq!(rules[1].title, "Sample - IOS");
        assert!(rules[2].websocket);
        assert_eq!(rules[2].action, Action::Close);

        // Verify regex + JSON body matcher
        let req_match = Req {
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.example.com".into(),
            port: 443,
            path: "/v6/submit?ok=1".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: br#"{"user_id":"12345","device":"android","flag":true,"extra":"dropme"}"#.to_vec(),
        };
        assert!(rules[1].matches(&req_match, false));
        assert!(!rules[1].matches(&req_match, true));

        let mut req_other = req_match.clone();
        req_other.body = br#"{"user_id":"99999"}"#.to_vec();
        assert!(!rules[1].matches(&req_other, false));

        // Verify RFC 6902 JSON patch execution
        if let Action::Transform { req_json_patch, resp_status, .. } = &rules[1].action {
            assert_eq!(*resp_status, 201);
            let mut doc: serde_json::Value = serde_json::from_slice(&req_match.body).unwrap();
            let changed = apply_json_patch(&mut doc, req_json_patch).unwrap();
            assert!(changed);
            assert_eq!(doc["device"], "ios");
            assert_eq!(doc["flag"], false);
            assert!(doc.get("extra").is_none());
        } else {
            panic!("expected Transform action");
        }

        // Round-trip export -> import
        let exported = serde_json::to_string(&export_htkrules(&rules)).unwrap();
        let reparsed = parse_rules_file(&exported, 1).unwrap();
        assert_eq!(reparsed.len(), 3);
        assert_eq!(reparsed[1].title, "Sample - IOS");
    }
}

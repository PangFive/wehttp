//! The intercepting proxy: plain HTTP, HTTPS (decrypted with our local CA),
//! WebSocket pass-through, mock rules and breakpoints.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};

use crate::model::*;

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type BoxIo = Box<dyn Io>;

const MAX_HEAD: usize = 256 * 1024;

pub struct Head {
    pub first: String,
    pub headers: Headers,
}

impl Head {
    fn parts(&self) -> (String, String, String) {
        let mut it = self.first.splitn(3, ' ');
        let a = it.next().unwrap_or("").to_string();
        let b = it.next().unwrap_or("").to_string();
        let c = it.next().unwrap_or("").to_string();
        (a, b, c)
    }
}

pub async fn read_head<R: AsyncBufRead + Unpin>(r: &mut R) -> io::Result<Option<Head>> {
    let mut total = 0usize;
    let first;
    loop {
        let mut line = Vec::new();
        let n = r.read_until(b'\n', &mut line).await?;
        if n == 0 {
            return Ok(None);
        }
        total += n;
        let s = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
        if !s.is_empty() {
            first = s;
            break;
        }
        if total > 1024 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "garbage before request"));
        }
    }
    let mut headers = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = r.read_until(b'\n', &mut line).await?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "connection closed mid-headers"));
        }
        total += n;
        if total > MAX_HEAD {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "headers too large"));
        }
        let s = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
        if s.is_empty() {
            break;
        }
        if let Some((k, v)) = s.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    Ok(Some(Head { first, headers }))
}

pub async fn read_body<R: AsyncBufRead + Unpin>(
    r: &mut R,
    headers: &Headers,
    until_eof: bool,
) -> io::Result<Vec<u8>> {
    let te = header(headers, "transfer-encoding").unwrap_or("").to_ascii_lowercase();
    if te.contains("chunked") {
        let mut out = Vec::new();
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).await? == 0 {
                break;
            }
            let size_str = line.trim().split(';').next().unwrap_or("").trim().to_string();
            if size_str.is_empty() {
                continue;
            }
            let size = usize::from_str_radix(&size_str, 16)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad chunk size"))?;
            if size == 0 {
                loop {
                    let mut t = String::new();
                    let n = r.read_line(&mut t).await?;
                    if n == 0 || t.trim().is_empty() {
                        break;
                    }
                }
                break;
            }
            let start = out.len();
            out.resize(start + size, 0);
            r.read_exact(&mut out[start..]).await?;
            let mut crlf = String::new();
            r.read_line(&mut crlf).await?;
        }
        return Ok(out);
    }
    if let Some(cl) = header(headers, "content-length").and_then(|v| v.trim().parse::<usize>().ok())
    {
        let mut buf = vec![0u8; cl];
        r.read_exact(&mut buf).await?;
        return Ok(buf);
    }
    if until_eof {
        let mut v = Vec::new();
        match r.read_to_end(&mut v).await {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {}
            Err(e) if !v.is_empty() => {
                let _ = e;
            }
            Err(e) => return Err(e),
        }
        return Ok(v);
    }
    Ok(Vec::new())
}

const HOP: [&str; 8] = [
    "connection",
    "proxy-connection",
    "keep-alive",
    "transfer-encoding",
    "te",
    "trailer",
    "upgrade",
    "proxy-authorization",
];

fn is_hop(name: &str, keep_upgrade: bool) -> bool {
    let l = name.to_ascii_lowercase();
    if keep_upgrade && (l == "connection" || l == "upgrade") {
        return false;
    }
    HOP.contains(&l.as_str())
}

fn host_header_value(req: &Req) -> String {
    let h = if req.host.contains(':') {
        format!("[{}]", req.host)
    } else {
        req.host.clone()
    };
    if req.port == default_port(&req.scheme) {
        h
    } else {
        format!("{h}:{}", req.port)
    }
}

/// `via` = plain HTTP forwarded through an upstream proxy: absolute-form target + proxy auth.
fn encode_request(req: &Req, upgrade: bool, via: Option<&UpProxy>) -> Vec<u8> {
    let target = match via {
        Some(_) if req.path.starts_with('/') => format!(
            "{}://{}{}",
            req.scheme.to_ascii_lowercase(),
            host_header_value(req),
            req.path
        ),
        _ => req.path.clone(),
    };
    let mut out = format!("{} {} HTTP/1.1\r\n", req.method, target);
    if let Some(auth) = via.and_then(|p| p.auth.as_ref()) {
        out.push_str(&format!("Proxy-Authorization: Basic {auth}\r\n"));
    }
    let mut has_host = false;
    for (k, v) in &req.headers {
        if is_hop(k, upgrade) || k.eq_ignore_ascii_case("content-length") {
            continue;
        }
        if k.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    if !has_host {
        out.push_str(&format!("Host: {}\r\n", host_header_value(req)));
    }
    let needs_len = !req.body.is_empty()
        || matches!(req.method.as_str(), "POST" | "PUT" | "PATCH");
    if needs_len {
        out.push_str(&format!("Content-Length: {}\r\n", req.body.len()));
    }
    if !upgrade {
        out.push_str("Connection: close\r\n");
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(&req.body);
    bytes
}

fn encode_response(resp: &Resp, method: &str, keep_alive: bool) -> Vec<u8> {
    let reason = if resp.reason.is_empty() {
        reason_phrase(resp.status)
    } else {
        resp.reason.as_str()
    };
    let mut out = format!("HTTP/1.1 {} {}\r\n", resp.status, reason);
    let no_body = method.eq_ignore_ascii_case("HEAD")
        || resp.status < 200
        || resp.status == 204
        || resp.status == 304;
    for (k, v) in &resp.headers {
        if is_hop(k, false) {
            continue;
        }
        if k.eq_ignore_ascii_case("content-length") && !method.eq_ignore_ascii_case("HEAD") {
            continue;
        }
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    if !no_body {
        out.push_str(&format!("Content-Length: {}\r\n", resp.body.len()));
    }
    out.push_str(if keep_alive {
        "Connection: keep-alive\r\n"
    } else {
        "Connection: close\r\n"
    });
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    if !no_body {
        bytes.extend_from_slice(&resp.body);
    }
    bytes
}

fn simple_response(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Resp {
    Resp {
        status,
        reason: reason_phrase(status).into(),
        headers: vec![("Content-Type".into(), content_type.into())],
        body: body.into(),
    }
}

// ---------------------------------------------------------------- upstream proxy

/// Another HTTP proxy that ReqScope chains to (corporate proxy, Burp, etc.).
#[derive(Clone, Debug, PartialEq)]
pub struct UpProxy {
    pub host: String,
    pub port: u16,
    /// Base64 `user:pass` for `Proxy-Authorization: Basic`.
    pub auth: Option<String>,
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Accepts `http://[user:pass@]host[:port]` or bare `host:port` (default port 8080).
pub fn parse_upstream_proxy(s: &str) -> Result<Option<UpProxy>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let rest = match s.find("://") {
        Some(i) => {
            let scheme = s[..i].to_ascii_lowercase();
            if scheme != "http" {
                return Err(format!(
                    "Only http:// upstream proxies are supported (got {scheme}://)"
                ));
            }
            &s[i + 3..]
        }
        None => s,
    };
    let rest = rest.trim_end_matches('/');
    let (auth, hostport) = match rest.rfind('@') {
        Some(i) => (Some(&rest[..i]), &rest[i + 1..]),
        None => (None, rest),
    };
    let (host, port) = split_host_port(hostport, 8080);
    if host.is_empty() || port == 0 {
        return Err(format!("'{s}' isn't a valid upstream proxy address"));
    }
    use base64::Engine;
    let auth = auth
        .filter(|a| !a.is_empty())
        .map(|a| base64::engine::general_purpose::STANDARD.encode(percent_decode(a)));
    Ok(Some(UpProxy { host, port, auth }))
}

/// `true` when `host` matches the bypass list (`example.com`, `*.corp`, `.local`, `*`).
pub fn bypasses(list: &str, host: &str) -> bool {
    let h = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    list.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .any(|e| {
            if e == "*" {
                return true;
            }
            let suffix = e.trim_start_matches('*');
            if let Some(bare) = suffix.strip_prefix('.') {
                h == bare || h.ends_with(suffix)
            } else {
                h == e
            }
        })
}

fn proxy_for(sh: &Shared, host: &str) -> Result<Option<UpProxy>, String> {
    let s = sh.settings.read().unwrap();
    if s.upstream_proxy.trim().is_empty() || bypasses(&s.upstream_bypass, host) {
        return Ok(None);
    }
    parse_upstream_proxy(&s.upstream_proxy)
}

async fn dial(host: &str, port: u16) -> Result<TcpStream, String> {
    let tcp = tokio::time::timeout(Duration::from_secs(15), TcpStream::connect((host, port)))
        .await
        .map_err(|_| format!("Timed out connecting to {host}:{port}"))?
        .map_err(|e| format!("Couldn't connect to {host}:{port}: {e}"))?;
    let _ = tcp.set_nodelay(true);
    Ok(tcp)
}

/// Open a raw tunnel to `host:port` through the upstream proxy with `CONNECT`.
async fn tunnel(p: &UpProxy, host: &str, port: u16) -> Result<TcpStream, String> {
    let mut tcp = dial(&p.host, p.port)
        .await
        .map_err(|e| format!("Upstream proxy unreachable: {e}"))?;
    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(a) = &p.auth {
        req.push_str(&format!("Proxy-Authorization: Basic {a}\r\n"));
    }
    req.push_str("\r\n");
    let fut = async {
        tcp.write_all(req.as_bytes())
            .await
            .map_err(|e| format!("Upstream proxy: sending CONNECT failed: {e}"))?;
        // Byte at a time so nothing after the proxy's reply is swallowed.
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            let n = tcp
                .read(&mut b)
                .await
                .map_err(|e| format!("Upstream proxy: reading reply failed: {e}"))?;
            if n == 0 {
                return Err("Upstream proxy closed the connection during CONNECT".to_string());
            }
            head.push(b[0]);
            if head.len() > 16 * 1024 {
                return Err("Upstream proxy sent an oversized CONNECT reply".to_string());
            }
        }
        let text = String::from_utf8_lossy(&head);
        let line = text.lines().next().unwrap_or("").to_string();
        let code: u16 = line
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        if !(200..300).contains(&code) {
            let hint = if code == 407 { " (check the user:password in the upstream proxy address)" } else { "" };
            return Err(format!("Upstream proxy refused {target}: {line}{hint}"));
        }
        Ok(())
    };
    tokio::time::timeout(Duration::from_secs(20), fut)
        .await
        .map_err(|_| "Upstream proxy didn't answer CONNECT in time".to_string())??;
    Ok(tcp)
}

/// Raw TCP to `host:port`, through the upstream proxy when one applies.
async fn open_tcp(sh: &Shared, host: &str, port: u16) -> Result<TcpStream, String> {
    match proxy_for(sh, host)? {
        Some(p) => tunnel(&p, host, port).await,
        None => dial(host, port).await,
    }
}

// ---------------------------------------------------------------- upstream

/// With `forward_ok`, plain HTTP through an upstream proxy is sent in absolute form over a
/// direct proxy connection (works with proxies that only allow CONNECT to 443); the returned
/// `UpProxy` tells the caller to encode it that way.
async fn connect(
    sh: &Shared,
    scheme: &str,
    host: &str,
    port: u16,
    forward_ok: bool,
) -> Result<(BoxIo, Option<UpProxy>), String> {
    let tls = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("wss");
    let proxy = proxy_for(sh, host)?;
    if let (false, true, Some(p)) = (tls, forward_ok, proxy.as_ref()) {
        let tcp = dial(&p.host, p.port)
            .await
            .map_err(|e| format!("Upstream proxy unreachable: {e}"))?;
        return Ok((Box::new(tcp), Some(p.clone())));
    }
    let tcp = match proxy {
        Some(p) => tunnel(&p, host, port).await?,
        None => dial(host, port).await?,
    };
    if tls {
        let cfg = if sh.settings.read().unwrap().ignore_upstream_tls {
            sh.tls_insecure.clone()
        } else {
            sh.tls_secure.clone()
        };
        let name = rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|_| format!("'{host}' isn't a valid server name"))?;
        let tls = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_rustls::TlsConnector::from(cfg).connect(name, tcp),
        )
        .await
        .map_err(|_| format!("Timed out during the secure handshake with {host}"))?
        .map_err(|e| format!("Secure connection to {host} failed: {e}"))?;
        Ok((Box::new(tls), None))
    } else {
        Ok((Box::new(tcp), None))
    }
}

/// Send a request to the real server and read the full response.
pub async fn upstream(sh: &Shared, req: &Req) -> Result<Resp, String> {
    let (stream, via) = connect(sh, &req.scheme, &req.host, req.port, true).await?;
    let mut s = BufReader::new(stream);
    let fut = async {
        s.get_mut()
            .write_all(&encode_request(req, false, via.as_ref()))
            .await
            .map_err(|e| format!("Sending the request failed: {e}"))?;
        s.get_mut().flush().await.map_err(|e| e.to_string())?;
        let head = loop {
            let head = read_head(&mut s)
                .await
                .map_err(|e| format!("Reading the response failed: {e}"))?
                .ok_or_else(|| "The server closed the connection without replying".to_string())?;
            let (_, code, _) = head.parts();
            let code: u16 = code.parse().unwrap_or(0);
            if (100..200).contains(&code) && code != 101 {
                continue;
            }
            break head;
        };
        let (_, code, reason) = head.parts();
        let status: u16 = code
            .parse()
            .map_err(|_| format!("The server sent a strange status line: {}", head.first))?;
        let no_body = req.method.eq_ignore_ascii_case("HEAD")
            || status == 204
            || status == 304
            || status < 200;
        let body = if no_body {
            Vec::new()
        } else {
            read_body(&mut s, &head.headers, true)
                .await
                .map_err(|e| format!("Reading the response body failed: {e}"))?
        };
        let mut headers = head.headers;
        if header(&headers, "transfer-encoding").is_some() {
            remove_header(&mut headers, "transfer-encoding");
        }
        Ok(Resp {
            status,
            reason,
            headers,
            body,
        })
    };
    tokio::time::timeout(Duration::from_secs(120), fut)
        .await
        .map_err(|_| "The server took longer than 2 minutes to reply".to_string())?
}

// ---------------------------------------------------------------- listener

pub async fn run(sh: Arc<Shared>, mut cfg: watch::Receiver<(u16, bool)>) {
    loop {
        let (want, all) = *cfg.borrow_and_update();
        let ip = if all { "0.0.0.0" } else { "127.0.0.1" };
        let mut bound = None;
        let mut last_err = String::new();
        for port in want..want.saturating_add(30) {
            match TcpListener::bind((ip, port)).await {
                Ok(l) => {
                    bound = Some((l, port));
                    break;
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        match bound {
            Some((listener, port)) => {
                *sh.status.lock().unwrap() = ProxyStatus {
                    port: Some(port),
                    error: None,
                };
                sh.repaint();
                loop {
                    tokio::select! {
                        r = listener.accept() => {
                            if let Ok((s, peer)) = r {
                                tokio::spawn(handle_client(s, peer, sh.clone(), port));
                            }
                        }
                        c = cfg.changed() => {
                            if c.is_err() { return; }
                            break;
                        }
                    }
                }
            }
            None => {
                *sh.status.lock().unwrap() = ProxyStatus {
                    port: None,
                    error: Some(format!("Couldn't open port {want}: {last_err}")),
                };
                sh.repaint();
                if cfg.changed().await.is_err() {
                    return;
                }
            }
        }
    }
}

struct Target {
    scheme: &'static str,
    host: String,
    port: u16,
}

/// Minimal TLS ClientHello SNI extractor so transparent TLS connections (e.g. from
/// HTTP Toolkit's Android VPN) know the real target hostname even if the TLS handshake fails.
fn extract_tls_sni(buf: &[u8]) -> Option<String> {
    // TLS record header: 0x16, major, minor, len(2)
    if buf.len() < 9 || buf[0] != 0x16 {
        return None;
    }
    let rec_len = u16::from_be_bytes([buf[3], buf[4]]) as usize;
    let rec = buf.get(5..5 + rec_len.min(buf.len() - 5))?;
    // Handshake header: 0x01 (ClientHello), len(3)
    if rec.len() < 38 || rec[0] != 0x01 {
        return None;
    }
    let mut i = 4 + 2 + 32; // skip hs header, legacy_version, random
    // session_id
    let sid_len = *rec.get(i)? as usize;
    i += 1 + sid_len;
    // cipher_suites
    let cs_len = u16::from_be_bytes([*rec.get(i)?, *rec.get(i + 1)?]) as usize;
    i += 2 + cs_len;
    // compression_methods
    let comp_len = *rec.get(i)? as usize;
    i += 1 + comp_len;
    // extensions
    let ext_total = u16::from_be_bytes([*rec.get(i)?, *rec.get(i + 1)?]) as usize;
    i += 2;
    let ext_end = (i + ext_total).min(rec.len());
    while i + 4 <= ext_end {
        let etype = u16::from_be_bytes([rec[i], rec[i + 1]]);
        let elen = u16::from_be_bytes([rec[i + 2], rec[i + 3]]) as usize;
        i += 4;
        if i + elen > ext_end {
            break;
        }
        if etype == 0x0000 && elen >= 5 {
            // server_name_list: list_len(2), name_type(1)==0, name_len(2), name
            let name_type = rec[i + 2];
            let name_len = u16::from_be_bytes([rec[i + 3], rec[i + 4]]) as usize;
            if name_type == 0x00 && 5 + name_len <= elen {
                let s = std::str::from_utf8(&rec[i + 5..i + 5 + name_len]).ok()?;
                if !s.is_empty() {
                    return Some(s.to_string());
                }
            }
        }
        i += elen;
    }
    None
}

async fn handle_client(stream: TcpStream, peer: SocketAddr, sh: Arc<Shared>, own_port: u16) {
    let _ = stream.set_nodelay(true);

    // Peek initial bytes like mockttp's httpolyglot so a single port speaks:
    //  - 0x16: direct transparent TLS (used by HTTP Toolkit Android VPN for raw port-443 TCP)
    //  - 0x05: SOCKS5 proxy
    //  - otherwise: HTTP proxy / HTTP CONNECT / transparent HTTP
    let mut peek_buf = [0u8; 2048];
    let n = match tokio::time::timeout(Duration::from_secs(30), stream.peek(&mut peek_buf)).await {
        Ok(Ok(n)) if n > 0 => n,
        _ => return,
    };

    if peek_buf[0] == 0x16 {
        let sni = extract_tls_sni(&peek_buf[..n]).unwrap_or_else(|| "unknown".into());
        accept_tls(stream, sni, 443, peer, sh, own_port).await;
        return;
    }

    if peek_buf[0] == 0x05 {
        handle_socks5(stream, peer, sh, own_port).await;
        return;
    }

    let mut conn = BufReader::new(stream);
    let head = match read_head(&mut conn).await {
        Ok(Some(h)) => h,
        _ => return,
    };
    let (method, target, _) = head.parts();
    if !method.eq_ignore_ascii_case("CONNECT") {
        serve(conn, Some(head), None, peer, sh, own_port).await;
        return;
    }
    let (host, port) = split_host_port(&target, 443);
    if conn
        .get_mut()
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await
        .is_err()
    {
        return;
    }
    let tcp = conn.into_inner();
    let mut first = [0u8; 2048];
    let n = match tokio::time::timeout(Duration::from_secs(30), tcp.peek(&mut first)).await {
        Ok(Ok(n)) if n > 0 => n,
        _ => return,
    };
    if first[0] != 0x16 {
        let t = Target {
            scheme: "http",
            host,
            port,
        };
        serve(BufReader::new(tcp), None, Some(t), peer, sh, own_port).await;
        return;
    }
    let effective = extract_tls_sni(&first[..n]).unwrap_or(host);
    accept_tls(tcp, effective, port, peer, sh, own_port).await;
}

async fn handle_socks5(mut tcp: TcpStream, peer: SocketAddr, sh: Arc<Shared>, own_port: u16) {
    let mut hdr = [0u8; 2];
    if tcp.read_exact(&mut hdr).await.is_err() || hdr[0] != 0x05 {
        return;
    }
    let mut methods = vec![0u8; hdr[1] as usize];
    if tcp.read_exact(&mut methods).await.is_err() {
        return;
    }
    // Reply: version 5, no auth (0x00)
    if tcp.write_all(&[0x05, 0x00]).await.is_err() {
        return;
    }
    let mut req = [0u8; 4];
    if tcp.read_exact(&mut req).await.is_err() || req[0] != 0x05 || req[1] != 0x01 {
        let _ = tcp.write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
        return;
    }
    let host = match req[3] {
        0x01 => {
            let mut ip = [0u8; 4];
            if tcp.read_exact(&mut ip).await.is_err() {
                return;
            }
            std::net::Ipv4Addr::from(ip).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            if tcp.read_exact(&mut len).await.is_err() {
                return;
            }
            let mut dom = vec![0u8; len[0] as usize];
            if tcp.read_exact(&mut dom).await.is_err() {
                return;
            }
            String::from_utf8_lossy(&dom).into_owned()
        }
        0x04 => {
            let mut ip = [0u8; 16];
            if tcp.read_exact(&mut ip).await.is_err() {
                return;
            }
            std::net::Ipv6Addr::from(ip).to_string()
        }
        _ => return,
    };
    let mut port_b = [0u8; 2];
    if tcp.read_exact(&mut port_b).await.is_err() {
        return;
    }
    let port = u16::from_be_bytes(port_b);
    if tcp
        .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await
        .is_err()
    {
        return;
    }
    let mut first = [0u8; 2048];
    let n = match tokio::time::timeout(Duration::from_secs(30), tcp.peek(&mut first)).await {
        Ok(Ok(n)) if n > 0 => n,
        _ => return,
    };
    if first[0] == 0x16 {
        let effective = extract_tls_sni(&first[..n]).unwrap_or(host);
        accept_tls(tcp, effective, port, peer, sh, own_port).await;
    } else {
        let t = Target {
            scheme: "http",
            host,
            port,
        };
        serve(BufReader::new(tcp), None, Some(t), peer, sh, own_port).await;
    }
}

async fn accept_tls(
    tcp: TcpStream,
    host: String,
    port: u16,
    peer: SocketAddr,
    sh: Arc<Shared>,
    own_port: u16,
) {
    let cfg = {
        let ca_guard = sh.ca.read().unwrap();
        match ca_guard.as_ref() {
            Ok(ca) => match ca.server_config_for(&host) {
                Ok(c) => Some(c),
                Err(e) => {
                    drop(ca_guard);
                    record_tls_failure(&sh, &host, port, peer, e);
                    return;
                }
            },
            Err(_) => None,
        }
    };
    let Some(cfg) = cfg else {
        // No certificate: can't read HTTPS, so just pass it through unread.
        blind_tunnel(&sh, tcp, &host, port).await;
        return;
    };
    match tokio_rustls::TlsAcceptor::from(cfg).accept(tcp).await {
        Ok(tls) => {
            let effective_host = tls
                .get_ref()
                .1
                .server_name()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or(host);
            let t = Target {
                scheme: "https",
                host: effective_host,
                port,
            };
            serve(BufReader::new(tls), None, Some(t), peer, sh, own_port).await;
        }
        Err(e) => {
            let msg = e.to_string();
            let lower = msg.to_ascii_lowercase();
            let why = if lower.contains("certificate") || lower.contains("alert") {
                format!("The client didn't trust ReqScope's certificate ({msg})")
            } else if lower.contains("eof") {
                format!(
                    "Client closed TLS handshake ({msg}) — either ReqScope's CA isn't installed on this device yet, the device clock is earlier than the cert's NotBefore date, or this app/system service ignores user CAs / uses certificate pinning."
                )
            } else {
                format!("Secure handshake with the client failed ({msg})")
            };
            record_tls_failure(&sh, &host, port, peer, why);
        }
    }
}

async fn blind_tunnel(sh: &Shared, mut client: TcpStream, host: &str, port: u16) {
    if let Ok(mut up) = open_tcp(sh, host, port).await {
        let _ = tokio::io::copy_bidirectional(&mut client, &mut up).await;
    }
}

fn record_tls_failure(sh: &Shared, host: &str, port: u16, peer: SocketAddr, why: String) {
    if !sh.capturing() {
        return;
    }
    let req = Req {
        method: "CONNECT".into(),
        scheme: "https".into(),
        host: host.to_string(),
        port,
        path: "/".into(),
        headers: Vec::new(),
        body: Vec::new(),
    };
    let id = sh.add_exchange(Kind::TlsFailure, &req, peer.to_string(), "Unknown".into());
    sh.fail(Some(id), why);
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin + Send>(
    mut conn: BufReader<S>,
    mut first: Option<Head>,
    tunnel: Option<Target>,
    peer: SocketAddr,
    sh: Arc<Shared>,
    own_port: u16,
) {
    loop {
        let head = match first.take() {
            Some(h) => h,
            None => match read_head(&mut conn).await {
                Ok(Some(h)) => h,
                _ => return,
            },
        };
        match handle_one(&mut conn, head, tunnel.as_ref(), peer, &sh, own_port).await {
            Ok(true) => continue,
            _ => {
                let _ = conn.get_mut().shutdown().await;
                return;
            }
        }
    }
}

fn is_self(host: &str, port: u16, own_port: u16) -> bool {
    let h = host.to_ascii_lowercase();
    h == LOCAL_HOST
        || h == "reqscope"
        || h == "android.httptoolkit.tech"
        || h == "amiusing.httptoolkit.tech"
        || (port == own_port
            && matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1" | "0.0.0.0"))
}

async fn write_resp<S: AsyncWrite + Unpin>(
    conn: &mut S,
    resp: &Resp,
    method: &str,
    keep_alive: bool,
) -> io::Result<()> {
    conn.write_all(&encode_response(resp, method, keep_alive)).await?;
    conn.flush().await
}

async fn handle_one<S: AsyncRead + AsyncWrite + Unpin + Send>(
    conn: &mut BufReader<S>,
    head: Head,
    tunnel: Option<&Target>,
    peer: SocketAddr,
    sh: &Arc<Shared>,
    own_port: u16,
) -> io::Result<bool> {
    let (method, target, version) = head.parts();
    let method = method.to_ascii_uppercase();
    if header(&head.headers, "expect")
        .map(|v| v.eq_ignore_ascii_case("100-continue"))
        .unwrap_or(false)
    {
        conn.get_mut().write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
    }
    let body = read_body(conn, &head.headers, false).await?;

    let conn_hdr = header(&head.headers, "connection")
        .or_else(|| header(&head.headers, "proxy-connection"))
        .unwrap_or("")
        .to_ascii_lowercase();
    let keep_alive = if version.eq_ignore_ascii_case("HTTP/1.0") {
        conn_hdr.contains("keep-alive")
    } else {
        !conn_hdr.contains("close")
    };
    let upgrade = header(&head.headers, "upgrade").is_some() && conn_hdr.contains("upgrade");

    // Work out where this request is going.
    let (scheme, host, port, path) = if let Some(t) = tunnel {
        let path = if target.starts_with('/') {
            target.clone()
        } else {
            parse_url(&target).map(|u| u.3).unwrap_or_else(|| "/".into())
        };
        let (eff_host, eff_port) = if t.host.is_empty() || t.host == "unknown" {
            let h = header(&head.headers, "host").unwrap_or("");
            if h.is_empty() {
                (t.host.clone(), t.port)
            } else {
                split_host_port(h, t.port)
            }
        } else {
            (t.host.clone(), t.port)
        };
        (t.scheme.to_string(), eff_host, eff_port, path)
    } else if let Some(u) = parse_url(&target).filter(|_| target.contains("://")) {
        u
    } else {
        // Origin-form request: either meant for ReqScope itself (e.g. /android, /certificate.crt)
        // or a transparent plain-HTTP request forwarded from Android VPN with a real external Host.
        let host_hdr = header(&head.headers, "host").unwrap_or("");
        let (h, p) = split_host_port(host_hdr, 80);
        let is_own_lan = p == own_port
            && (h.parse::<std::net::IpAddr>().is_ok()
                || matches!(h.to_ascii_lowercase().as_str(), "localhost"));
        if host_hdr.is_empty() || is_self(&h, p, own_port) || is_own_lan {
            let resp = local_page(sh, &target, host_hdr, own_port);
            write_resp(conn.get_mut(), &resp, &method, keep_alive).await?;
            return Ok(keep_alive);
        }
        let path = if target.starts_with('/') {
            target.clone()
        } else {
            format!("/{target}")
        };
        ("http".to_string(), h, p, path)
    };

    if is_self(&host, port, own_port) {
        let host_hdr = if host.eq_ignore_ascii_case("android.httptoolkit.tech")
            || host.eq_ignore_ascii_case("amiusing.httptoolkit.tech")
        {
            host.as_str()
        } else {
            header(&head.headers, "host").unwrap_or("")
        };
        let resp = local_page(sh, &path, host_hdr, own_port);
        write_resp(conn.get_mut(), &resp, &method, keep_alive).await?;
        return Ok(keep_alive);
    }

    let mut req = Req {
        method,
        scheme,
        host,
        port,
        path,
        headers: head.headers,
        body,
    };
    let source = source_from_ua(header(&req.headers, "user-agent"));
    let recording = sh.capturing();

    if upgrade {
        let id = recording.then(|| {
            sh.add_exchange(Kind::WebSocket, &req, peer.to_string(), source.clone())
        });
        if let Some(ws_rule) = sh.match_rule_ws(&req) {
            if ws_rule.action != Action::Passthrough {
                if let Some(id) = id {
                    let name = ws_rule.display_name();
                    sh.update(id, |x| x.mocked_by = Some(name));
                }
            }
            match ws_rule.action {
                Action::Close => {
                    sh.fail(id, "WebSocket closed on purpose by a modify rule");
                    return Ok(false);
                }
                Action::Timeout => {
                    sh.fail(id, "WebSocket timed out on purpose by a modify rule");
                    tokio::time::sleep(Duration::from_secs(300)).await;
                    return Ok(false);
                }
                Action::Delay { ms } => {
                    tokio::time::sleep(Duration::from_millis(ms.min(600_000))).await;
                }
                _ => {}
            }
        }
        pipe_upgrade(conn, &req, id, sh).await;
        return Ok(false);
    }

    let id = recording.then(|| sh.add_exchange(Kind::Http, &req, peer.to_string(), source));
    let rule = sh.match_rule(&req);
    let mut pause_response = false;
    let mut resp_transform: Option<RespTransform> = None;

    if let Some(rule) = rule {
        if rule.action != Action::Passthrough {
            if let Some(id) = id {
                let name = rule.display_name();
                sh.update(id, |x| x.mocked_by = Some(name));
            }
        }
        match rule.action {
            Action::Passthrough => {}
            Action::Respond {
                status,
                headers,
                body,
            } => {
                let resp = Resp {
                    status,
                    reason: reason_phrase(status).into(),
                    headers: parse_headers_text(&headers),
                    body: body.into_bytes(),
                };
                sh.finish(id, &resp);
                write_resp(conn.get_mut(), &resp, &req.method, keep_alive).await?;
                return Ok(keep_alive);
            }
            Action::RespondFile { status, headers, path } => {
                let resp = match std::fs::read(path.trim()) {
                    Ok(body) => {
                        let mut h = parse_headers_text(&headers);
                        if header(&h, "content-type").is_none() {
                            set_header(&mut h, "Content-Type", guess_content_type(&path));
                        }
                        Resp { status, reason: reason_phrase(status).into(), headers: h, body }
                    }
                    Err(e) => simple_response(
                        500,
                        "text/plain; charset=utf-8",
                        format!("ReqScope rule couldn't read {}: {e}
", path.trim()),
                    ),
                };
                sh.finish(id, &resp);
                write_resp(conn.get_mut(), &resp, &req.method, keep_alive).await?;
                return Ok(keep_alive);
            }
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
                let mut req_changed = apply_header_edits(&mut req.headers, &req_headers);
                if let Ok(Some(b)) =
                    find_replace_body(&req.headers, &req.body, &req_find, &req_replace, req_regex)
                {
                    remove_header(&mut req.headers, "content-encoding");
                    req.body = b;
                    req_changed = true;
                }
                if req_changed {
                    if let Some(id) = id {
                        let r2 = req.clone();
                        sh.update(id, move |x| x.req = r2);
                    }
                }
                if !req_json_patch.trim().is_empty() && !req.body.is_empty() {
                    let decoded =
                        decode_body(&req.headers, &req.body).unwrap_or_else(|_| req.body.clone());
                    if let Ok(mut doc) = serde_json::from_slice::<serde_json::Value>(&decoded) {
                        if let Ok(true) = apply_json_patch(&mut doc, &req_json_patch) {
                            if let Ok(bytes) = serde_json::to_vec(&doc) {
                                remove_header(&mut req.headers, "content-encoding");
                                req.body = bytes;
                                if let Some(id) = id {
                                    let r2 = req.clone();
                                    sh.update(id, move |x| x.req = r2);
                                }
                            }
                        }
                    }
                }
                let rt = RespTransform {
                    status: resp_status,
                    json_patch: resp_json_patch,
                    headers: resp_headers,
                    find: resp_find,
                    replace: resp_replace,
                    regex: resp_regex,
                };
                if !rt.is_noop() {
                    resp_transform = Some(rt);
                }
            }
            Action::Forward { target } => {
                let t = if target.contains("://") {
                    target.clone()
                } else {
                    format!("http://{target}")
                };
                if let Some((s, h, p, _)) = parse_url(&t) {
                    req.scheme = s;
                    req.host = h;
                    req.port = p;
                    let hv = host_header_value(&req);
                    set_header(&mut req.headers, "Host", &hv);
                    if let Some(id) = id {
                        let r2 = req.clone();
                        sh.update(id, move |x| x.req = r2);
                    }
                }
            }
            Action::Delay { ms } => {
                tokio::time::sleep(Duration::from_millis(ms.min(600_000))).await;
            }
            Action::Close => {
                sh.fail(id, "Connection closed on purpose by a mock rule");
                return Ok(false);
            }
            Action::Timeout => {
                sh.fail(id, "Left hanging on purpose by a mock rule (time out)");
                tokio::time::sleep(Duration::from_secs(300)).await;
                return Ok(false);
            }
            Action::PauseRequest | Action::PauseBoth | Action::PauseResponse => {
                if let Some(id) = id {
                    if matches!(rule.action, Action::PauseRequest | Action::PauseBoth) {
                        let edit = EditReq::from_req(&req);
                        match pause(sh, id, Pause::Request(edit)).await {
                            Some(Decision::Continue(e)) => {
                                e.apply(&mut req);
                                let r2 = req.clone();
                                sh.update(id, move |x| x.req = r2);
                            }
                            Some(Decision::Respond(e)) | Some(Decision::ContinueResponse(e)) => {
                                let resp = e.to_resp();
                                sh.finish(Some(id), &resp);
                                write_resp(conn.get_mut(), &resp, &req.method, keep_alive).await?;
                                return Ok(keep_alive);
                            }
                            Some(Decision::Close) | None => {
                                sh.fail(Some(id), "Closed while paused");
                                return Ok(false);
                            }
                        }
                    }
                    pause_response =
                        matches!(rule.action, Action::PauseResponse | Action::PauseBoth);
                }
            }
        }
    }

    match upstream(sh, &req).await {
        Ok(mut resp) => {
            if let Some(rt) = resp_transform {
                rt.apply(&mut resp);
            }
            if pause_response {
                if let Some(id) = id {
                    match pause(sh, id, Pause::Response(EditResp::from_resp(&resp))).await {
                        Some(Decision::ContinueResponse(e)) | Some(Decision::Respond(e)) => {
                            resp = e.to_resp();
                        }
                        Some(Decision::Continue(_)) => {}
                        Some(Decision::Close) | None => {
                            sh.fail(Some(id), "Closed while the response was paused");
                            return Ok(false);
                        }
                    }
                }
            }
            sh.finish(id, &resp);
            write_resp(conn.get_mut(), &resp, &req.method, keep_alive).await?;
            Ok(keep_alive)
        }
        Err(e) => {
            sh.fail(id, e.clone());
            let resp = simple_response(
                502,
                "text/plain; charset=utf-8",
                format!("ReqScope couldn't reach {}:\n\n{e}\n", req.url()),
            );
            write_resp(conn.get_mut(), &resp, &req.method, keep_alive).await?;
            Ok(keep_alive)
        }
    }
}

struct RespTransform {
    status: u16,
    json_patch: String,
    headers: String,
    find: String,
    replace: String,
    regex: bool,
}

impl RespTransform {
    fn is_noop(&self) -> bool {
        self.status < 100
            && self.json_patch.trim().is_empty()
            && self.headers.trim().is_empty()
            && self.find.is_empty()
    }

    fn apply(&self, resp: &mut Resp) {
        if self.status >= 100 {
            resp.status = self.status;
            resp.reason = reason_phrase(self.status).into();
        }
        if let Ok(Some(b)) =
            find_replace_body(&resp.headers, &resp.body, &self.find, &self.replace, self.regex)
        {
            remove_header(&mut resp.headers, "content-encoding");
            resp.body = b;
        }
        if !self.json_patch.trim().is_empty() && !resp.body.is_empty() {
            let decoded =
                decode_body(&resp.headers, &resp.body).unwrap_or_else(|_| resp.body.clone());
            if let Ok(mut doc) = serde_json::from_slice::<serde_json::Value>(&decoded) {
                if let Ok(true) = apply_json_patch(&mut doc, &self.json_patch) {
                    if let Ok(bytes) = serde_json::to_vec(&doc) {
                        remove_header(&mut resp.headers, "content-encoding");
                        resp.body = bytes;
                    }
                }
            }
        }
        // Headers last, so a rule can also set Content-Type / Content-Encoding explicitly.
        apply_header_edits(&mut resp.headers, &self.headers);
    }
}

fn guess_content_type(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "json" => "application/json",
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "xml" => "application/xml",
        "txt" | "log" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

async fn pause(sh: &Arc<Shared>, id: u64, p: Pause) -> Option<Decision> {
    let (tx, rx) = oneshot::channel();
    sh.breakpoints.lock().unwrap().insert(id, tx);
    sh.update(id, move |x| {
        x.pause = Some(p);
        x.state = State::Paused;
    });
    let d = rx.await.ok();
    sh.breakpoints.lock().unwrap().remove(&id);
    sh.update(id, |x| {
        x.pause = None;
        if x.state == State::Paused {
            x.state = State::Pending;
        }
    });
    d
}

/// WebSockets and other upgrades: forward the handshake, then copy bytes both ways.
async fn pipe_upgrade<S: AsyncRead + AsyncWrite + Unpin + Send>(
    conn: &mut BufReader<S>,
    req: &Req,
    id: Option<u64>,
    sh: &Arc<Shared>,
) {
    let up = match connect(sh, &req.scheme, &req.host, req.port, false).await {
        Ok((u, _)) => u,
        Err(e) => {
            sh.fail(id, e.clone());
            let resp = simple_response(502, "text/plain", e);
            let _ = write_resp(conn.get_mut(), &resp, &req.method, false).await;
            return;
        }
    };
    let mut up = BufReader::new(up);
    if up.get_mut().write_all(&encode_request(req, true, None)).await.is_err() {
        sh.fail(id, "Couldn't send the upgrade request");
        return;
    }
    let head = match read_head(&mut up).await {
        Ok(Some(h)) => h,
        _ => {
            sh.fail(id, "The server closed the connection during the upgrade");
            return;
        }
    };
    let (_, code, reason) = head.parts();
    let status: u16 = code.parse().unwrap_or(0);
    let mut raw = format!("{}\r\n", head.first);
    for (k, v) in &head.headers {
        raw.push_str(&format!("{k}: {v}\r\n"));
    }
    raw.push_str("\r\n");
    if conn.get_mut().write_all(raw.as_bytes()).await.is_err() {
        return;
    }
    let resp = Resp {
        status,
        reason,
        headers: head.headers.clone(),
        body: Vec::new(),
    };
    sh.finish(id, &resp);
    if status != 101 {
        return;
    }
    let _ = tokio::io::copy_bidirectional(conn, &mut up).await;
    if let Some(id) = id {
        sh.update(id, |x| {
            x.duration_ms = Some(x.started.elapsed().as_secs_f64() * 1000.0);
        });
    }
}

/// The local pages served when you browse to the proxy itself (status, CA cert, Android QR setup).
fn local_page(sh: &Shared, path: &str, host_hdr: &str, port: u16) -> Resp {
    let clean_path = path.split('?').next().unwrap_or(path);
    // Android companion app pairing handshake: GET http://android.httptoolkit.tech/config
    if host_hdr.eq_ignore_ascii_case("android.httptoolkit.tech") && clean_path.starts_with("/config")
    {
        if let Ok(ca) = &*sh.ca.read().unwrap() {
            let body = serde_json::json!({ "certificate": ca.cert_pem }).to_string();
            return simple_response(200, "application/json", body);
        }
        return simple_response(500, "application/json", r#"{"error":"No certificate available"}"#);
    }
    if clean_path.starts_with("/certificate") || clean_path.starts_with("/ca") {
        if let Ok(ca) = &*sh.ca.read().unwrap() {
            let is_crt = clean_path.ends_with(".crt") || clean_path.ends_with(".cer");
            let filename = if is_crt {
                "reqscope-ca.crt"
            } else {
                "reqscope-ca.pem"
            };
            let mut r = simple_response(200, "application/x-x509-ca-cert", ca.cert_pem.clone());
            r.headers.push((
                "Content-Disposition".into(),
                format!("attachment; filename=\"{filename}\""),
            ));
            return r;
        }
        return simple_response(404, "text/plain", "No certificate available");
    }
    if clean_path.starts_with("/android") {
        let (proxy_host, _) = split_host_port(
            if host_hdr.is_empty() {
                "127.0.0.1"
            } else {
                host_hdr
            },
            port,
        );
        let fp = sh
            .ca
            .read()
            .unwrap()
            .as_ref()
            .map(|c| c.fingerprint.clone())
            .unwrap_or_else(|_| "unavailable".into());
        let html = format!(
            r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{APP_NAME} — Android Setup</title>
<style>
body{{font-family:system-ui,-apple-system,sans-serif;background:#1b1e26;color:#f0f2f7;margin:0;padding:20px;line-height:1.5}}
.wrap{{max-width:480px;margin:0 auto}}
.card{{background:#2b2f3a;border:1px solid #353a48;border-radius:8px;padding:18px;margin-bottom:14px}}
h1{{margin:0 0 6px;font-size:22px}}
h2{{margin:0 0 10px;font-size:15px;color:#98a0b0;text-transform:uppercase;letter-spacing:.04em}}
.btn{{display:block;width:100%;box-sizing:border-box;text-align:center;background:#2f55d4;color:#fff;text-decoration:none;font-weight:600;padding:13px 16px;border-radius:6px;border:0;font-size:15px;cursor:pointer}}
.btn-sec{{background:#232731;border:1px solid #4a5162;color:#f0f2f7;padding:8px 12px;border-radius:5px;font-size:13px;cursor:pointer}}
.row{{display:flex;align-items:center;justify-content:space-between;background:#151820;border:1px solid #353a48;border-radius:5px;padding:10px 12px;margin-bottom:8px}}
code{{font-family:ui-monospace,monospace;font-size:15px;color:#47b876}}
.dim{{color:#98a0b0;font-size:13px}}
ol{{margin:6px 0 0;padding-left:20px}}li{{margin-bottom:6px}}
.ok{{color:#47b876;font-weight:600}}
</style></head><body><div class="wrap">
<div class="card"><h1>{APP_NAME} Android Setup</h1><div class="ok">&#10003; Phone can reach this computer</div></div>
<div class="card"><h2>1. Install CA Certificate (HTTPS)</h2>
<a class="btn" href="/certificate.crt">Download CA Certificate (.crt)</a>
<ol class="dim">
<li>Tap the button above to download <b>reqscope-ca.crt</b>.</li>
<li>Open Android <b>Settings &rsaquo; Security &rsaquo; Encryption &amp; credentials &rsaquo; Install a certificate &rsaquo; CA certificate</b>.</li>
<li>Select <b>reqscope-ca.crt</b> and confirm.</li>
</ol>
<div class="dim" style="margin-top:8px;word-break:break-all">SHA-256: {fp}</div></div>
<div class="card"><h2>2. Set Wi-Fi Manual Proxy</h2>
<div class="row"><div><div class="dim">Proxy hostname</div><code id="h">{proxy_host}</code></div><button class="btn-sec" onclick="cp('h',this)">Copy</button></div>
<div class="row"><div><div class="dim">Proxy port</div><code id="p">{port}</code></div><button class="btn-sec" onclick="cp('p',this)">Copy</button></div>
<ol class="dim">
<li>Open Android <b>Settings &rsaquo; Wi-Fi</b> &rsaquo; tap your current network &rsaquo; <b>Edit &rsaquo; Proxy &rsaquo; Manual</b>.</li>
<li>Paste the hostname and port above, then Save.</li>
<li>Browse any site — requests will appear live in {APP_NAME} &rsaquo; View.</li>
</ol></div>
</div>
<script>function cp(id,b){{var t=document.getElementById(id).textContent;navigator.clipboard?navigator.clipboard.writeText(t):null;b.textContent='Copied';setTimeout(function(){{b.textContent='Copy'}},1200);}}</script>
</body></html>"#
        );
        return simple_response(200, "text/html; charset=utf-8", html);
    }
    let html = format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>{APP_NAME} is connected</title>
<style>body{{font-family:system-ui,sans-serif;background:#1b1e26;color:#f0f2f7;display:flex;align-items:center;justify-content:center;height:100vh;margin:0}}
.c{{background:#2b2f3a;border:1px solid #353a48;border-radius:8px;padding:36px 44px;max-width:520px}}
h1{{margin:0 0 8px;font-size:24px}}.ok{{color:#47b876}}a{{color:#5896f5}}code{{background:#151820;padding:2px 6px;border-radius:4px}}</style></head>
<body><div class="c"><h1 class="ok">&#10003; This client is connected</h1>
<p>Everything it sends now goes through <b>{APP_NAME}</b> on port <code>{port}</code>.
Open the <b>View</b> page in {APP_NAME} to watch the traffic.</p>
<p>Setting up a phone or another device? <a href="/certificate.crt">Download the certificate (.crt)</a> or open <a href="/android">Android Setup</a>.</p></div></body></html>"#
    );
    simple_response(200, "text/html; charset=utf-8", html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_upstream_proxy_forms() {
        assert_eq!(parse_upstream_proxy("  ").unwrap(), None);
        let p = parse_upstream_proxy("proxy.corp:3128").unwrap().unwrap();
        assert_eq!((p.host.as_str(), p.port, p.auth.clone()), ("proxy.corp", 3128, None));
        let p = parse_upstream_proxy("http://10.0.0.1").unwrap().unwrap();
        assert_eq!((p.host.as_str(), p.port), ("10.0.0.1", 8080));
        // user "a@b" / password "p:w" percent-encoded
        let p = parse_upstream_proxy("http://a%40b:p%3Aw@h:81/").unwrap().unwrap();
        assert_eq!((p.host.as_str(), p.port), ("h", 81));
        assert_eq!(p.auth.as_deref(), Some("YUBiOnA6dw==")); // base64("a@b:p:w")
        assert!(parse_upstream_proxy("socks5://h:1080").is_err());
    }

    #[test]
    fn bypass_list_matching() {
        let l = "localhost, 127.0.0.1;*.corp .local";
        assert!(bypasses(l, "localhost"));
        assert!(bypasses(l, "127.0.0.1"));
        assert!(bypasses(l, "git.corp"));
        assert!(bypasses(l, "corp"));
        assert!(bypasses(l, "printer.local"));
        assert!(!bypasses(l, "example.com"));
        assert!(!bypasses(l, "notcorp"));
        assert!(bypasses("*", "anything"));
    }

    #[test]
    fn forwarded_request_uses_absolute_form_and_auth() {
        let req = Req {
            method: "GET".into(),
            scheme: "http".into(),
            host: "example.com".into(),
            port: 8080,
            path: "/a?b=1".into(),
            headers: vec![("Proxy-Authorization".into(), "Basic leaked".into())],
            body: Vec::new(),
        };
        let p = UpProxy { host: "p".into(), port: 1, auth: Some("dTpw".into()) };
        let out = String::from_utf8(encode_request(&req, false, Some(&p))).unwrap();
        assert!(out.starts_with("GET http://example.com:8080/a?b=1 HTTP/1.1\r\n"), "{out}");
        assert!(out.contains("Proxy-Authorization: Basic dTpw\r\n"));
        assert!(!out.contains("leaked"));
        let direct = String::from_utf8(encode_request(&req, false, None)).unwrap();
        assert!(direct.starts_with("GET /a?b=1 HTTP/1.1\r\n"));
    }
}

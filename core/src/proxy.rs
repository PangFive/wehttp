//! The intercepting proxy: plain HTTP, HTTPS (decrypted with our local CA),
//! transparent TLS/HTTP (from the Android VPN TUN stack), explicit HTTP/CONNECT,
//! SOCKS5, WebSocket pass-through, and `.htkrules` mocking/transforms.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
    ReadBuf,
};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use crate::model::*;

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type BoxIo = Box<dyn Io>;

const MAX_HEAD: usize = 256 * 1024;

// ---------------------------------------------------------------- stream wrappers

/// Wraps any client stream to count uploaded (read from client) and downloaded (written to client)
/// wire bytes into `Shared::bytes_up` / `Shared::bytes_down`.
pub struct CountingIo<S> {
    inner: S,
    sh: Arc<Shared>,
}

impl<S> CountingIo<S> {
    pub fn new(inner: S, sh: Arc<Shared>) -> Self {
        Self { inner, sh }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for CountingIo<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let res = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &res {
            let n = buf.filled().len().saturating_sub(before);
            if n > 0 {
                self.sh.bytes_up.fetch_add(n as u64, Ordering::Relaxed);
            }
        }
        res
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for CountingIo<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let res = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = &res {
            if *n > 0 {
                self.sh.bytes_down.fetch_add(*n as u64, Ordering::Relaxed);
            }
        }
        res
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Replays already-peeked prefix bytes before delegating reads to `inner`.
pub struct PrefixedIo<S> {
    prefix: Vec<u8>,
    pos: usize,
    inner: S,
}

impl<S> PrefixedIo<S> {
    pub fn new(inner: S, prefix: Vec<u8>) -> Self {
        Self {
            prefix,
            pos: 0,
            inner,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for PrefixedIo<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.pos < self.prefix.len() {
            let avail = &self.prefix[self.pos..];
            let n = avail.len().min(buf.remaining());
            buf.put_slice(&avail[..n]);
            self.pos += n;
            if self.pos == self.prefix.len() {
                self.prefix = Vec::new();
                self.pos = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for PrefixedIo<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

async fn peek_initial<S: AsyncRead + Unpin>(stream: &mut S) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(30), stream.read(&mut buf))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "initial read timeout"))??;
    if n == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof before first byte"));
    }
    buf.truncate(n);

    // If it looks like a TLS record whose ClientHello spanned multiple reads, grab the rest.
    if buf[0] == 0x16 && buf.len() >= 5 {
        let rec_len = u16::from_be_bytes([buf[3], buf[4]]) as usize;
        let want = (5 + rec_len).min(16 * 1024);
        while buf.len() < want {
            let mut tmp = vec![0u8; want - buf.len()];
            match tokio::time::timeout(Duration::from_millis(250), stream.read(&mut tmp)).await {
                Ok(Ok(0)) | Err(_) => break,
                Ok(Ok(m)) => buf.extend_from_slice(&tmp[..m]),
                Ok(Err(e)) => return Err(e),
            }
        }
    }

    Ok(buf)
}

// ---------------------------------------------------------------- HTTP parsing & encoding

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
        let s = String::from_utf8_lossy(&line)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if !s.is_empty() {
            first = s;
            break;
        }
        if total > 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "garbage before request",
            ));
        }
    }
    let mut headers = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = r.read_until(b'\n', &mut line).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connection closed mid-headers",
            ));
        }
        total += n;
        if total > MAX_HEAD {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "headers too large",
            ));
        }
        let s = String::from_utf8_lossy(&line)
            .trim_end_matches(['\r', '\n'])
            .to_string();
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
    let te = header(headers, "transfer-encoding")
        .unwrap_or("")
        .to_ascii_lowercase();
    if te.contains("chunked") {
        let mut out = Vec::new();
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).await? == 0 {
                break;
            }
            let size_str = line
                .trim()
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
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

fn encode_request(req: &Req, upgrade: bool) -> Vec<u8> {
    let mut out = format!("{} {} HTTP/1.1\r\n", req.method, req.path);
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
    let needs_len = !req.body.is_empty() || matches!(req.method.as_str(), "POST" | "PUT" | "PATCH");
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

// ---------------------------------------------------------------- upstream

async fn dial(host: &str, port: u16) -> Result<TcpStream, String> {
    let tcp = tokio::time::timeout(Duration::from_secs(15), TcpStream::connect((host, port)))
        .await
        .map_err(|_| format!("Timed out connecting to {host}:{port}"))?
        .map_err(|e| format!("Couldn't connect to {host}:{port}: {e}"))?;
    let _ = tcp.set_nodelay(true);
    Ok(tcp)
}

async fn connect_upstream(
    sh: &Shared,
    scheme: &str,
    dial_host: &str,
    tls_host: &str,
    port: u16,
) -> Result<BoxIo, String> {
    let tls = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("wss");
    let tcp = dial(dial_host, port).await?;
    if tls {
        let cfg = if sh.ignore_upstream_tls.load(Ordering::Relaxed) {
            sh.tls_insecure.clone()
        } else {
            sh.tls_secure.clone()
        };
        let name = rustls::pki_types::ServerName::try_from(tls_host.to_string())
            .map_err(|_| format!("'{tls_host}' isn't a valid server name"))?;
        let tls = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_rustls::TlsConnector::from(cfg).connect(name, tcp),
        )
        .await
        .map_err(|_| format!("Timed out during the secure handshake with {tls_host}"))?
        .map_err(|e| format!("Secure connection to {tls_host} failed: {e}"))?;
        Ok(Box::new(tls))
    } else {
        Ok(Box::new(tcp))
    }
}

pub async fn upstream(sh: &Shared, req: &Req, dial_host: Option<&str>) -> Result<Resp, String> {
    let target_host = dial_host.unwrap_or(&req.host);
    let stream = connect_upstream(sh, &req.scheme, target_host, &req.host, req.port).await?;
    let mut s = BufReader::new(stream);
    let fut = async {
        s.get_mut()
            .write_all(&encode_request(req, false))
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

pub async fn start_listener(
    sh: Arc<Shared>,
    port: u16,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(u16, tokio::task::JoinHandle<()>), String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("Couldn't bind 127.0.0.1:{port}: {e}"))?;
    let actual_port = listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(port);

    sh.proxy_port.store(actual_port, Ordering::Relaxed);
    sh.proxy_running.store(true, Ordering::Relaxed);

    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                r = listener.accept() => {
                    if let Ok((s, peer)) = r {
                        let _ = s.set_nodelay(true);
                        tokio::spawn(handle_stream(s, peer, None, sh.clone(), actual_port));
                    }
                }
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
        sh.proxy_running.store(false, Ordering::Relaxed);
    });

    Ok((actual_port, handle))
}

#[derive(Clone)]
struct Target {
    scheme: &'static str,
    host: String,
    port: u16,
    had_sni: bool,
    dial_host: Option<String>,
}

/// Minimal TLS ClientHello SNI extractor so transparent TLS connections know the target
/// hostname even before/if the handshake fails.
pub fn extract_tls_sni(buf: &[u8]) -> Option<String> {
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

/// Unified entry point for both explicit proxy `TcpStream` (`dst_hint = None`)
/// and transparent TUN TCP streams (`dst_hint = Some(original_dst)`).
pub async fn handle_stream<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    peer: SocketAddr,
    dst_hint: Option<SocketAddr>,
    sh: Arc<Shared>,
    own_port: u16,
) {
    let mut counting = CountingIo::new(stream, sh.clone());
    let prefix = match peek_initial(&mut counting).await {
        Ok(p) => p,
        Err(_) => return,
    };
    let first_byte = prefix[0];
    let prefixed = PrefixedIo::new(counting, prefix);

    if first_byte == 0x16 {
        let sni = extract_tls_sni(&prefixed.prefix);
        let fallback_host = dst_hint
            .map(|d| d.ip().to_string())
            .unwrap_or_else(|| "unknown".into());
        let port = dst_hint.map(|d| d.port()).unwrap_or(443);
        let had_sni = sni.is_some();
        let host = sni.unwrap_or(fallback_host);
        // Dial by SNI name when we have one: the client may have picked an IPv6
        // address that this network can't reach. Raw dst IP is only the fallback.
        let dial_hint = if had_sni {
            None
        } else {
            dst_hint.map(|d| d.ip().to_string())
        };
        accept_tls(
            prefixed, host, had_sni, port, peer, dst_hint, dial_hint, sh, own_port,
        )
        .await;
        return;
    }

    if first_byte == 0x05 && dst_hint.is_none() {
        handle_socks5(prefixed, peer, sh, own_port).await;
        return;
    }

    let mut conn = BufReader::new(prefixed);
    let head = match read_head(&mut conn).await {
        Ok(Some(h)) => h,
        _ => return,
    };
    let (method, target, _) = head.parts();
    if dst_hint.is_some() || !method.eq_ignore_ascii_case("CONNECT") {
        serve(conn, Some(head), None, dst_hint, peer, sh, own_port).await;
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
    let mut inner = conn.into_inner();
    let first = match peek_initial(&mut inner).await {
        Ok(p) => p,
        Err(_) => return,
    };
    let is_tls = first[0] == 0x16;
    let sni = if is_tls { extract_tls_sni(&first) } else { None };
    let wrapped = PrefixedIo::new(inner, first);
    let dial_hint = host
        .parse::<std::net::IpAddr>()
        .ok()
        .map(|ip| ip.to_string());
    if !is_tls {
        let t = Target {
            scheme: "http",
            host,
            port,
            had_sni: true,
            dial_host: dial_hint,
        };
        serve(BufReader::new(wrapped), None, Some(t), None, peer, sh, own_port).await;
        return;
    }
    let had_sni = sni.is_some();
    let effective = sni.unwrap_or(host);
    accept_tls(
        wrapped, effective, had_sni, port, peer, None, dial_hint, sh, own_port,
    )
    .await;
}

async fn handle_socks5<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    mut tcp: S,
    peer: SocketAddr,
    sh: Arc<Shared>,
    own_port: u16,
) {
    let mut hdr = [0u8; 2];
    if tcp.read_exact(&mut hdr).await.is_err() || hdr[0] != 0x05 {
        return;
    }
    let mut methods = vec![0u8; hdr[1] as usize];
    if tcp.read_exact(&mut methods).await.is_err() {
        return;
    }
    if tcp.write_all(&[0x05, 0x00]).await.is_err() {
        return;
    }
    let mut req = [0u8; 4];
    if tcp.read_exact(&mut req).await.is_err() || req[0] != 0x05 || req[1] != 0x01 {
        let _ = tcp
            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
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
    let first = match peek_initial(&mut tcp).await {
        Ok(p) => p,
        Err(_) => return,
    };
    let is_tls = first[0] == 0x16;
    let sni = if is_tls { extract_tls_sni(&first) } else { None };
    let wrapped = PrefixedIo::new(tcp, first);
    if is_tls {
        let had_sni = sni.is_some();
        let effective = sni.unwrap_or(host);
        accept_tls(wrapped, effective, had_sni, port, peer, None, None, sh, own_port).await;
    } else {
        let t = Target {
            scheme: "http",
            host,
            port,
            had_sni: true,
            dial_host: None,
        };
        serve(BufReader::new(wrapped), None, Some(t), None, peer, sh, own_port).await;
    }
}

async fn accept_tls<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    host: String,
    had_sni: bool,
    port: u16,
    peer: SocketAddr,
    dst_hint: Option<SocketAddr>,
    dial_hint: Option<String>,
    sh: Arc<Shared>,
    own_port: u16,
) {
    if sh.is_passthrough_host(&host) {
        let target_host = if had_sni {
            host.as_str()
        } else {
            dial_hint.as_deref().unwrap_or(&host)
        };
        blind_tunnel(&sh, stream, target_host, port).await;
        return;
    }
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
        blind_tunnel(&sh, stream, dial_hint.as_deref().unwrap_or(&host), port).await;
        return;
    };
    match tokio_rustls::TlsAcceptor::from(cfg).accept(stream).await {
        Ok(tls) => {
            let sni = tls
                .get_ref()
                .1
                .server_name()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let effective_had_sni = had_sni || sni.is_some();
            let effective_host = sni.unwrap_or(host);
            let t = Target {
                scheme: "https",
                host: effective_host,
                port,
                had_sni: effective_had_sni,
                dial_host: dial_hint,
            };
            serve(
                BufReader::new(tls),
                None,
                Some(t),
                dst_hint,
                peer,
                sh,
                own_port,
            )
            .await;
        }
        Err(e) => {
            let msg = e.to_string();
            let lower = msg.to_ascii_lowercase();
            let why = if lower.contains("certificate") || lower.contains("alert") {
                format!("The client didn't trust We HTTP's certificate ({msg})")
            } else if lower.contains("eof") {
                format!(
                    "Client closed TLS handshake ({msg}) — either We HTTP's CA isn't installed on this device yet, the device clock is earlier than the cert's NotBefore date, or this app/system service ignores user CAs / uses certificate pinning."
                )
            } else {
                format!("Secure handshake with the client failed ({msg})")
            };
            record_tls_failure(&sh, &host, port, peer, why);
            if sh.auto_passthrough_tls.load(Ordering::Relaxed) {
                sh.add_passthrough_host(&host);
            }
        }
    }
}

async fn blind_tunnel<S: AsyncRead + AsyncWrite + Unpin>(
    _sh: &Shared,
    mut client: S,
    host: &str,
    port: u16,
) {
    if let Ok(mut up) = dial(host, port).await {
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
    let id = sh.add_exchange(Kind::TlsFailure, &req, peer.to_string(), None);
    sh.fail(Some(id), why);
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin + Send>(
    mut conn: BufReader<S>,
    mut first: Option<Head>,
    tunnel: Option<Target>,
    dst_hint: Option<SocketAddr>,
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
        match handle_one(&mut conn, head, tunnel.as_ref(), dst_hint, peer, &sh, own_port).await {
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
        || (own_port > 0
            && port == own_port
            && matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1" | "0.0.0.0"))
}

async fn write_resp<S: AsyncWrite + Unpin>(
    conn: &mut S,
    resp: &Resp,
    method: &str,
    keep_alive: bool,
) -> io::Result<()> {
    conn.write_all(&encode_response(resp, method, keep_alive))
        .await?;
    conn.flush().await
}

async fn handle_one<S: AsyncRead + AsyncWrite + Unpin + Send>(
    conn: &mut BufReader<S>,
    head: Head,
    tunnel: Option<&Target>,
    dst_hint: Option<SocketAddr>,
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
        conn.get_mut()
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .await?;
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

    let (scheme, host, port, path) = if let Some(t) = tunnel {
        let path = if target.starts_with('/') {
            target.clone()
        } else {
            parse_url(&target).map(|u| u.3).unwrap_or_else(|| "/".into())
        };
        let (eff_host, eff_port) = if !t.had_sni || t.host.is_empty() || t.host == "unknown" {
            let h = header(&head.headers, "host").unwrap_or("");
            if h.is_empty() {
                if !t.host.is_empty() && t.host != "unknown" {
                    (t.host.clone(), t.port)
                } else if let Some(dst) = dst_hint {
                    (dst.ip().to_string(), dst.port())
                } else {
                    (t.host.clone(), t.port)
                }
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
        let host_hdr = header(&head.headers, "host").unwrap_or("");
        let fallback_port = dst_hint.map(|d| d.port()).unwrap_or(80);
        let (h, p) = if host_hdr.is_empty() {
            match dst_hint {
                Some(dst) => (dst.ip().to_string(), dst.port()),
                None => (String::new(), fallback_port),
            }
        } else {
            split_host_port(host_hdr, fallback_port)
        };

        let is_own_lan = own_port > 0
            && p == own_port
            && (h.parse::<std::net::IpAddr>().is_ok()
                || matches!(h.to_ascii_lowercase().as_str(), "localhost"));
        if dst_hint.is_none() && (host_hdr.is_empty() || is_self(&h, p, own_port) || is_own_lan) {
            let resp = local_page(sh, &target, host_hdr);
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
        let resp = local_page(sh, &path, host_hdr);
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
    // Prefer the hostname (Host/SNI) over the captured destination IP, see accept path.
    let host_is_name = !req.host.is_empty() && req.host.parse::<std::net::IpAddr>().is_err();
    let mut dial_host: Option<String> = tunnel
        .and_then(|t| t.dial_host.clone())
        .or_else(|| if host_is_name { None } else { dst_hint.map(|d| d.ip().to_string()) });
    let source = source_from_ua(header(&req.headers, "user-agent"));
    let recording = sh.capturing();

    if upgrade {
        let id = recording
            .then(|| sh.add_exchange(Kind::WebSocket, &req, peer.to_string(), source.clone()));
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
        pipe_upgrade(conn, &req, dial_host.as_deref(), id, sh).await;
        return Ok(false);
    }

    let id = recording.then(|| sh.add_exchange(Kind::Http, &req, peer.to_string(), source));

    // Apply proxy-level API Location Override before rules / upstream
    if let Some(loc_tag) = sh.apply_location_override(&mut req) {
        if let Some(id) = id {
            let r2 = req.clone();
            sh.update(id, move |x| {
                x.req = r2;
                if x.mocked_by.is_none() {
                    x.mocked_by = Some(loc_tag);
                }
            });
        }
    }

    let rule = sh.match_rule(&req);
    let mut resp_transform: Option<RespTransform> = None;

    if let Some(rule) = rule {
        if rule.action != Action::Passthrough {
            if let Some(id) = id {
                let name = rule.display_name();
                sh.update(id, |x| x.mocked_by = Some(name));
            }
        }
        match rule.action {
            Action::Passthrough
            | Action::PauseRequest
            | Action::PauseResponse
            | Action::PauseBoth => {}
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
            Action::RespondFile {
                status,
                headers,
                path,
            } => {
                let resp = match std::fs::read(path.trim()) {
                    Ok(body) => {
                        let mut h = parse_headers_text(&headers);
                        if header(&h, "content-type").is_none() {
                            set_header(&mut h, "Content-Type", guess_content_type(&path));
                        }
                        Resp {
                            status,
                            reason: reason_phrase(status).into(),
                            headers: h,
                            body,
                        }
                    }
                    Err(e) => simple_response(
                        500,
                        "text/plain; charset=utf-8",
                        format!("We HTTP rule couldn't read {}: {e}\n", path.trim()),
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
                    dial_host = None;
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
        }
    }

    // Race the upstream against the client hanging up. Apps like Dio give up after
    // a receive timeout; without this the exchange would stay "pending" forever.
    let outcome = tokio::select! {
        r = upstream(sh, &req, dial_host.as_deref()) => Some(r),
        _ = client_gone(conn) => None,
    };
    let Some(outcome) = outcome else {
        sh.fail(
            id,
            "Aborted: the client closed the connection before the server responded",
        );
        return Ok(false);
    };
    match outcome {
        Ok(mut resp) => {
            if let Some(rt) = resp_transform {
                rt.apply(&mut resp);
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
                format!("We HTTP couldn't reach {}:\n\n{e}\n", req.url()),
            );
            write_resp(conn.get_mut(), &resp, &req.method, keep_alive).await?;
            Ok(keep_alive)
        }
    }
}

/// Resolves when the client closes (EOF or error). Never resolves if the client
/// sends more data (pipelining): that data stays buffered for the next request.
async fn client_gone<S: AsyncRead + Unpin>(conn: &mut BufReader<S>) {
    match conn.fill_buf().await {
        Ok(buf) if !buf.is_empty() => std::future::pending::<()>().await,
        _ => {}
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

async fn pipe_upgrade<S: AsyncRead + AsyncWrite + Unpin + Send>(
    conn: &mut BufReader<S>,
    req: &Req,
    dial_host: Option<&str>,
    id: Option<u64>,
    sh: &Arc<Shared>,
) {
    let target_host = dial_host.unwrap_or(&req.host);
    let up = match connect_upstream(sh, &req.scheme, target_host, &req.host, req.port).await {
        Ok(u) => u,
        Err(e) => {
            sh.fail(id, e.clone());
            let resp = simple_response(502, "text/plain", e);
            let _ = write_resp(conn.get_mut(), &resp, &req.method, false).await;
            return;
        }
    };
    let mut up = BufReader::new(up);
    if up
        .get_mut()
        .write_all(&encode_request(req, true))
        .await
        .is_err()
    {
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

fn local_page(sh: &Shared, path: &str, host_hdr: &str) -> Resp {
    let clean_path = path.split('?').next().unwrap_or(path);
    if host_hdr.eq_ignore_ascii_case("android.httptoolkit.tech") && clean_path.starts_with("/config")
    {
        if let Ok(ca) = &*sh.ca.read().unwrap() {
            let body = serde_json::json!({ "certificate": ca.cert_pem }).to_string();
            return simple_response(200, "application/json", body);
        }
        return simple_response(
            500,
            "application/json",
            r#"{"error":"No certificate available"}"#,
        );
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
    simple_response(
        200,
        "application/json",
        serde_json::json!({
            "app": APP_NAME,
            "status": "ok",
        })
        .to_string(),
    )
}

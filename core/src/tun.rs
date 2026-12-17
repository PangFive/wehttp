//! Userspace TCP/IP stack on Android's VpnService TUN file descriptor using `ipstack`.
//!
//! - TCP streams are handed directly to `proxy::handle_stream` (transparent TLS/HTTP MITM).
//! - UDP packets to `10.215.0.1:53` (or DNS port 53) are forwarded to `8.8.8.8:53` over a normal UDP socket.
//! - All other UDP streams (including QUIC on 443) are dropped so apps fall back to TCP.

use std::sync::Arc;

use crate::model::Shared;

#[cfg(unix)]
mod unix_tun {
    use super::*;
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::pin::Pin;
    use std::sync::atomic::Ordering;
    use std::task::{ready, Context, Poll};
    use std::time::Duration;

    use ipstack::{IpStack, IpStackConfig, IpStackStream, TcpConfig};
    use tokio::io::unix::AsyncFd;
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
    use tokio::net::UdpSocket;
    use tokio::sync::watch;

    const VPN_DNS_ADDR: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 215, 0, 1));
    const UPSTREAM_DNS: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), 53);

    struct TunDevice(AsyncFd<OwnedFd>);

    impl TunDevice {
        fn from_raw_fd(fd: i32) -> io::Result<Self> {
            if fd < 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid TUN file descriptor",
                ));
            }
            // SAFETY: caller detached the Android ParcelFileDescriptor and transferred ownership here.
            let owned = unsafe { OwnedFd::from_raw_fd(fd) };
            let raw = owned.as_raw_fd();
            let flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
            if flags < 0 {
                return Err(io::Error::last_os_error());
            }
            let rc = unsafe { libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) };
            if rc < 0 {
                return Err(io::Error::last_os_error());
            }
            let async_fd = AsyncFd::new(owned)?;
            Ok(Self(async_fd))
        }
    }

    impl AsyncRead for TunDevice {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            loop {
                let mut guard = ready!(self.0.poll_read_ready(cx))?;
                let dst = buf.initialize_unfilled();
                match guard.try_io(|inner| {
                    let fd = inner.as_raw_fd();
                    let n =
                        unsafe { libc::read(fd, dst.as_mut_ptr() as *mut libc::c_void, dst.len()) };
                    if n < 0 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(n as usize)
                    }
                }) {
                    Ok(Ok(n)) => {
                        buf.advance(n);
                        return Poll::Ready(Ok(()));
                    }
                    Ok(Err(e)) => return Poll::Ready(Err(e)),
                    Err(_would_block) => continue,
                }
            }
        }
    }

    impl AsyncWrite for TunDevice {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            loop {
                let mut guard = ready!(self.0.poll_write_ready(cx))?;
                match guard.try_io(|inner| {
                    let fd = inner.as_raw_fd();
                    let n = unsafe {
                        libc::write(fd, buf.as_ptr() as *const libc::c_void, buf.len())
                    };
                    if n < 0 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(n as usize)
                    }
                }) {
                    Ok(res) => return Poll::Ready(res),
                    Err(_would_block) => continue,
                }
            }
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    pub async fn start_tun(
        sh: Arc<Shared>,
        fd: i32,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<tokio::task::JoinHandle<()>, String> {
        let device = TunDevice::from_raw_fd(fd).map_err(|e| format!("TUN fd setup: {e}"))?;

        let mut cfg = IpStackConfig::default();
        cfg.mtu(1500).map_err(|e| format!("MTU: {e}"))?;
        cfg.packet_information(false);
        cfg.udp_timeout(Duration::from_secs(15));

        let mut tcp_cfg = TcpConfig::default();
        tcp_cfg.timeout = Duration::from_secs(120);
        tcp_cfg.options = Some(vec![ipstack::TcpOptions::MaximumSegmentSize(1460)]);
        tcp_cfg.max_unacked_bytes = 256 * 1024;
        cfg.with_tcp_config(tcp_cfg);

        let mut ip_stack = IpStack::new(cfg, device);
        sh.tun_running.store(true, Ordering::Relaxed);

        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    accepted = ip_stack.accept() => {
                        match accepted {
                            Ok(IpStackStream::Tcp(tcp)) => {
                                let peer = tcp.local_addr();
                                let dst = tcp.peer_addr();
                                let own_port = sh.proxy_port.load(Ordering::Relaxed);
                                tokio::spawn(crate::proxy::handle_stream(
                                    tcp,
                                    peer,
                                    Some(dst),
                                    sh.clone(),
                                    own_port,
                                ));
                            }
                            Ok(IpStackStream::Udp(udp)) => {
                                let dst = udp.peer_addr();
                                if dst.port() == 53 && dst.ip() == VPN_DNS_ADDR {
                                    tokio::spawn(forward_dns_udp(udp, UPSTREAM_DNS, sh.clone()));
                                } else {
                                    // Drop all other UDP (including QUIC 443) so clients fall back to TCP.
                                    drop(udp);
                                }
                            }
                            Ok(IpStackStream::UnknownTransport(_)) => {}
                            Ok(IpStackStream::UnknownNetwork(_)) => {}
                            Err(_) => break,
                        }
                    }
                    _ = shutdown.changed() => {
                        if *shutdown.borrow() {
                            break;
                        }
                    }
                }
            }
            drop(ip_stack);
            sh.tun_running.store(false, Ordering::Relaxed);
        });

        Ok(handle)
    }

    async fn forward_dns_udp(
        mut udp: ipstack::IpStackUdpStream,
        upstream_dns: SocketAddr,
        sh: Arc<Shared>,
    ) {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
            return;
        };
        if sock.connect(upstream_dns).await.is_err() {
            return;
        }
        let mut tun_buf = vec![0u8; 4096];
        let mut net_buf = vec![0u8; 4096];

        loop {
            tokio::select! {
                res = tokio::time::timeout(Duration::from_secs(10), udp.read(&mut tun_buf)) => {
                    match res {
                        Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                        Ok(Ok(n)) => {
                            sh.bytes_up.fetch_add(n as u64, Ordering::Relaxed);
                            if sock.send(&tun_buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
                res = sock.recv(&mut net_buf) => {
                    match res {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            sh.bytes_down.fetch_add(n as u64, Ordering::Relaxed);
                            if udp.write_all(&net_buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(unix)]
pub use unix_tun::start_tun;

#[cfg(not(unix))]
pub async fn start_tun(
    _sh: Arc<Shared>,
    _fd: i32,
    _shutdown: tokio::sync::watch::Receiver<bool>,
) -> Result<tokio::task::JoinHandle<()>, String> {
    Err("TUN file descriptor is only supported on Unix/Android".into())
}

# ReqScope Mobile — interface contract (owner: orchestrator, do not change without asking)

Standalone Android HTTP(S) interceptor. Flutter UI + Rust core + Kotlin VpnService.

## Layout
| Path | Owner | What |
|---|---|---|
| `D:\Claude\HTTP\app\` | nobody | Desktop app (egui). READ ONLY reference. Never edit. |
| `D:\Claude\HTTP\core\` | Agent A (Rust) | New crate `reqscope_core`, `crate-type = ["cdylib", "rlib"]`. |
| `android_app/android/app/src/main/jniLibs/{arm64-v8a,x86_64}/libreqscope_core.so` | Agent A | Built output, copied in by `core/build-android.ps1`. |
| `android_app/android/` (Kotlin, Gradle, Manifest, res) | Agent B (Android) | VpnService, bridge, MethodChannel. |
| `android_app/lib/` (Dart UI) | Orchestrator | Do not touch. |

Package / applicationId: `id.reqscope.reqscope_mobile`. Rust toolchain targets installed: `aarch64-linux-android`, `x86_64-linux-android`. NDK: `D:\dev\android-sdk\ndk\28.2.13676358`. Flutter 3.50.3.

## Data flow
1. Kotlin `ReqScopeVpnService` calls `Builder().addAddress("10.215.0.2",32).addRoute("0.0.0.0",0).addDnsServer("10.215.0.1").addDisallowedApplication(packageName).setMtu(1500).establish()`.
   Own app is excluded, so the core's upstream sockets bypass the VPN (no `protect()` needed).
2. Kotlin passes the TUN fd to Rust with `CoreBridge.startTun(fd)` (Rust takes ownership via `detachFd()`).
3. Rust runs a userspace TCP/IP stack on the TUN fd (e.g. `ipstack` or `netstack-smoltcp` crate):
   - TCP: every accepted stream is handed to the same connection handler the proxy uses (peek first byte: `0x16` → transparent TLS MITM with SNI, else plain HTTP), with the original destination `ip:port` available as fallback when there is no SNI / Host.
   - UDP 53 to `10.215.0.1`: forward to `8.8.8.8:53` (or system resolver) over a normal UDP socket and write the reply back.
   - Other UDP (incl. QUIC 443): drop, so apps fall back to TCP.
4. Rust also listens on `127.0.0.1:<port>` as an explicit HTTP proxy (same handler as the desktop `proxy.rs`).
5. Flutter polls `CoreBridge.pollEvents` through a MethodChannel every ~500 ms.

## JNI surface (Kotlin `object CoreBridge` in package `id.reqscope.reqscope_mobile`, `System.loadLibrary("reqscope_core")`)
All strings UTF-8. Errors returned as negative ints or JSON `{"error":"..."}`, never panics across FFI (wrap with `catch_unwind`).

| Kotlin | JNI symbol | Behaviour |
|---|---|---|
| `external fun init(dataDir: String): Int` | `Java_id_reqscope_reqscope_1mobile_CoreBridge_init` | Create tokio runtime once, load or generate CA in `dataDir` (`ca.pem`, `ca.key`). 0 = ok. Idempotent. |
| `external fun startProxy(port: Int): Int` | `..._startProxy` | Listen `127.0.0.1:port`. 0 = ok. |
| `external fun startTun(fd: Int): Int` | `..._startTun` | Start the netstack on the fd. 0 = ok. |
| `external fun stop(): Int` | `..._stop` | Stop TUN + proxy, close fd. |
| `external fun caCertPem(): String` | `..._caCertPem` | PEM of the CA cert. |
| `external fun caCertDer(): ByteArray` | `..._caCertDer` | DER bytes (for `KeyChain.createInstallIntent`). |
| `external fun pollEvents(sinceId: Long): String` | `..._pollEvents` | JSON array of exchanges with `id > sinceId`, max 500. |
| `external fun getExchange(id: Long): String` | `..._getExchange` | Full JSON incl. headers + bodies (base64 if binary, text otherwise, capped at 1 MiB each). |
| `external fun setRules(json: String): Int` | `..._setRules` | Same JSON shape as desktop `.htkrules` import. 0 = ok. |
| `external fun clear(): Int` | `..._clear` | Clear captured exchanges. |
| `external fun stats(): String` | `..._stats` | `{"running":bool,"tun":bool,"port":int,"count":int,"bytesUp":int,"bytesDown":int}` |

### Exchange summary JSON (pollEvents item)
```json
{"id":12,"ts":1734300000123,"method":"GET","scheme":"https","host":"map.bpkp.go.id","port":443,
 "path":"/api/v6/presensi?x=1","status":200,"durationMs":431,"reqBytes":0,"respBytes":801,
 "mime":"application/json","app":null,"state":"done","error":null,"tlsFailed":false}
```
`state` ∈ `pending|done|error|tls_failed`. `tlsFailed:true` + `error` text when the client rejected our cert.

## MethodChannel `reqscope/core` (Kotlin ↔ Dart), owned by Agent B
Methods: `init`, `startVpn` (asks VPN consent via `VpnService.prepare`, then starts service; returns bool), `stopVpn`, `startProxy {port}`, `caCertPem`, `installCa` (exports CA to Downloads as `reqscope-ca.crt` and opens Settings → Install certificate, returns the saved path), `pollEvents {sinceId}`, `getExchange {id}`, `setRules {json}`, `clear`, `stats`, `vpnState`.
EventChannel `reqscope/vpn_state` emits `"connecting" | "connected" | "disconnected" | "error:<msg>"`.

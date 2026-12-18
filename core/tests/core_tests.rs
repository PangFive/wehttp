use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use reqscope_core::certs::Ca;
use reqscope_core::model::{Kind, Req, Shared};
use reqscope_core::proxy::{extract_tls_sni, handle_stream, start_listener};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "reqscope_core_test_{}_{}_{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn ca_generate_and_reload() {
    let dir = temp_dir("ca_reload");
    let ca1 = Ca::load_or_create(&dir).expect("generate CA");
    assert!(dir.join("ca.pem").exists());
    assert!(dir.join("ca.key").exists());
    assert!(ca1.cert_pem.contains("BEGIN CERTIFICATE"));
    assert!(!ca1.cert_der.is_empty());

    let ca2 = Ca::load_or_create(&dir).expect("reload CA");
    assert_eq!(ca1.fingerprint, ca2.fingerprint);
    assert_eq!(ca1.spki_fingerprint, ca2.spki_fingerprint);
    assert_eq!(ca1.cert_der.as_ref(), ca2.cert_der.as_ref());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn leaf_cert_contains_two_scts() {
    let dir = temp_dir("leaf_sct");
    let ca = Ca::load_or_create(&dir).expect("CA");
    let ck = ca.certified_key("api.example.com").expect("mint leaf");
    assert_eq!(ck.cert.len(), 2);

    let leaf_der = ck.cert[0].as_ref();
    let (_, x509) = x509_parser::parse_x509_certificate(leaf_der).expect("parse leaf X509");

    let sct_oid = x509_parser::oid_registry::Oid::from(&[1, 3, 6, 1, 4, 1, 11129, 2, 4, 2]).unwrap();
    let ext = x509
        .extensions()
        .iter()
        .find(|e| e.oid == sct_oid)
        .expect("CT Precertificate SCTs extension present");

    // Outer OCTET STRING wrapping SignedCertificateTimestampList (u16 total len, then 2x (u16 len + sct))
    let val = ext.value;
    assert!(val.len() > 4 && val[0] == 0x04);
    let list = if val[1] < 0x80 {
        &val[2..]
    } else {
        let n = (val[1] & 0x7f) as usize;
        &val[2 + n..]
    };
    let total_len = u16::from_be_bytes([list[0], list[1]]) as usize;
    assert_eq!(total_len + 2, list.len());

    let mut pos = 2;
    let mut count = 0;
    while pos + 2 <= list.len() {
        let sct_len = u16::from_be_bytes([list[pos], list[pos + 1]]) as usize;
        pos += 2;
        assert!(pos + sct_len <= list.len());
        assert_eq!(list[pos], 0x00); // SCT v1
        pos += sct_len;
        count += 1;
    }
    assert_eq!(count, 2);
    assert_eq!(pos, list.len());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sni_extraction_from_client_hello() {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );
    let server_name = rustls::pki_types::ServerName::try_from("map.bpkp.go.id".to_string()).unwrap();
    let mut conn = rustls::ClientConnection::new(cfg, server_name).unwrap();
    let mut hello_bytes = Vec::new();
    conn.write_tls(&mut hello_bytes).unwrap();

    assert_eq!(hello_bytes.first().copied(), Some(0x16));
    assert_eq!(extract_tls_sni(&hello_bytes).as_deref(), Some("map.bpkp.go.id"));
}

#[tokio::test]
async fn e2e_tls_client_through_explicit_proxy_to_local_server() {
    let dir = temp_dir("e2e_proxy");
    let sh = Arc::new(Shared::new(&dir).unwrap());
    sh.ignore_upstream_tls.store(true, Ordering::Relaxed);

    // 1. Local upstream HTTPS server (using a cert from our CA as a convenient server cert)
    let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let ca_clone = sh.ca.read().unwrap().as_ref().unwrap().clone();
    let upstream_tls_cfg = ca_clone.server_config_for("localhost").unwrap();

    let server_task = tokio::spawn(async move {
        let (tcp, _) = upstream_listener.accept().await.unwrap();
        let mut tls = tokio_rustls::TlsAcceptor::from(upstream_tls_cfg)
            .accept(tcp)
            .await
            .unwrap();
        let mut buf = vec![0u8; 4096];
        let n = tls.read(&mut buf).await.unwrap();
        let req_text = String::from_utf8_lossy(&buf[..n]);
        assert!(req_text.contains("GET /api/v6/presensi?x=1 HTTP/1.1"));

        let body = r#"{"ok":true,"source":"local"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        tls.write_all(resp.as_bytes()).await.unwrap();
        let _ = tls.shutdown().await;
    });

    // 2. Start explicit proxy on 127.0.0.1:0
    let (stop_tx, stop_rx) = watch::channel(false);
    let (proxy_port, proxy_task) = start_listener(sh.clone(), 0, stop_rx).await.unwrap();

    // 3. Connect tokio TLS client through CONNECT 127.0.0.1:<upstream_port>
    let mut tcp = TcpStream::connect(("127.0.0.1", proxy_port)).await.unwrap();
    let connect_req = format!(
        "CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
        upstream_addr.port(),
        upstream_addr.port()
    );
    tcp.write_all(connect_req.as_bytes()).await.unwrap();
    let mut resp_buf = [0u8; 256];
    let n = tcp.read(&mut resp_buf).await.unwrap();
    let connect_resp = String::from_utf8_lossy(&resp_buf[..n]);
    assert!(connect_resp.contains("200 Connection established"));

    // Trust our generated CA in the test client
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca_clone.cert_der.clone()).unwrap();
    let client_cfg = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );
    let sni = rustls::pki_types::ServerName::try_from("api.local.test".to_string()).unwrap();
    let mut tls_client = tokio_rustls::TlsConnector::from(client_cfg)
        .connect(sni, tcp)
        .await
        .expect("TLS client handshake with proxy MITM");

    tls_client
        .write_all(
            b"GET /api/v6/presensi?x=1 HTTP/1.1\r\nHost: api.local.test\r\nUser-Agent: OkHttp/4.12\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
    let mut full_resp = Vec::new();
    tls_client.read_to_end(&mut full_resp).await.unwrap();
    let full_text = String::from_utf8_lossy(&full_resp);
    assert!(full_text.contains("HTTP/1.1 200 OK"));
    assert!(full_text.contains(r#"{"ok":true,"source":"local"}"#));

    server_task.await.unwrap();

    // 4. Verify pollEvents JSON shape
    let events_json = sh.poll_events_json(0);
    let events: Vec<serde_json::Value> = serde_json::from_str(&events_json).unwrap();
    assert_eq!(events.len(), 1);
    let ev = &events[0];
    assert_eq!(ev["id"], 1);
    assert!(ev["ts"].as_u64().unwrap() > 0);
    assert_eq!(ev["method"], "GET");
    assert_eq!(ev["scheme"], "https");
    assert_eq!(ev["host"], "api.local.test");
    assert_eq!(ev["port"], upstream_addr.port());
    assert_eq!(ev["path"], "/api/v6/presensi?x=1");
    assert_eq!(ev["status"], 200);
    assert!(ev["durationMs"].is_u64());
    assert_eq!(ev["reqBytes"], 0);
    assert_eq!(ev["respBytes"], r#"{"ok":true,"source":"local"}"#.len() as u64);
    assert_eq!(ev["mime"], "application/json");
    assert_eq!(ev["app"], "OkHttp");
    assert_eq!(ev["state"], "done");
    assert!(ev["error"].is_null());
    assert_eq!(ev["tlsFailed"], false);

    // 5. Verify getExchange detail JSON shape & stats
    let detail_json = sh.get_exchange_json(1);
    let detail: serde_json::Value = serde_json::from_str(&detail_json).unwrap();
    assert_eq!(detail["response"]["body"], r#"{"ok":true,"source":"local"}"#);
    assert_eq!(detail["response"]["bodyEncoding"], "text");
    assert!(detail["request"]["headers"].is_array());

    let stats: serde_json::Value = serde_json::from_str(&sh.stats_json()).unwrap();
    assert_eq!(stats["running"], true);
    assert_eq!(stats["port"], proxy_port);
    assert_eq!(stats["count"], 1);
    assert!(stats["bytesUp"].as_u64().unwrap() > 0);
    assert!(stats["bytesDown"].as_u64().unwrap() > 0);

    let _ = stop_tx.send(true);
    let _ = proxy_task.await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn transparent_tls_fallback_and_tls_failure_recording() {
    let dir = temp_dir("transparent_tls");
    let sh = Arc::new(Shared::new(&dir).unwrap());

    // Simulate a client that does NOT trust our CA connecting via transparent TLS (no CONNECT)
    let (client_io, server_io) = tokio::io::duplex(16 * 1024);
    let peer: SocketAddr = "10.215.0.2:55123".parse().unwrap();
    let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();

    let sh_srv = sh.clone();
    let srv_task = tokio::spawn(async move {
        handle_stream(server_io, peer, Some(dst), sh_srv, 0).await;
    });

    // Empty root store -> client rejects our MITM cert
    let empty_roots = rustls::RootCertStore::empty();
    let client_cfg = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(empty_roots)
            .with_no_client_auth(),
    );
    let sni = rustls::pki_types::ServerName::try_from("example.org".to_string()).unwrap();
    let res = tokio_rustls::TlsConnector::from(client_cfg)
        .connect(sni, client_io)
        .await;
    assert!(res.is_err());

    srv_task.await.unwrap();

    let events: Vec<serde_json::Value> = serde_json::from_str(&sh.poll_events_json(0)).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["state"], "tls_failed");
    assert_eq!(events[0]["tlsFailed"], true);
    assert_eq!(events[0]["host"], "example.org");
    assert!(events[0]["error"].as_str().unwrap().len() > 5);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ring_buffer_and_binary_cap_and_rules() {
    let dir = temp_dir("model_checks");
    let sh = Shared::new(&dir).unwrap();

    // 5000-entry ring buffer check
    let req = Req {
        method: "GET".into(),
        scheme: "https".into(),
        host: "example.com".into(),
        port: 443,
        path: "/item".into(),
        headers: Vec::new(),
        body: Vec::new(),
    };
    for _ in 0..5005 {
        sh.add_exchange(Kind::Http, &req, "127.0.0.1:1".into(), None);
    }
    let stats: serde_json::Value = serde_json::from_str(&sh.stats_json()).unwrap();
    assert_eq!(stats["count"], 5000);
    let polled: Vec<serde_json::Value> = serde_json::from_str(&sh.poll_events_json(0)).unwrap();
    assert_eq!(polled.len(), 500);
    assert_eq!(polled[0]["id"], 6);

    // Binary body > 1 MiB cap check
    let mut big_req = req.clone();
    big_req.body = vec![0xFFu8; 1024 * 1024 + 512];
    let big_id = sh.add_exchange(Kind::Http, &big_req, "127.0.0.1:2".into(), None);
    let detail: serde_json::Value =
        serde_json::from_str(&sh.get_exchange_json(big_id)).unwrap();
    assert_eq!(detail["request"]["bodyEncoding"], "base64");
    assert_eq!(detail["request"]["truncated"], true);
    assert!(detail["request"]["bodyBase64"].is_string());

    // Rules import check (.htkrules shape)
    let htk = r#"{
        "items": [
            {
                "id": "r1",
                "type": "http",
                "activated": true,
                "title": "Mock health",
                "matchers": [
                    { "type": "method", "uiType": "GET" },
                    { "type": "simple-path", "path": "/health" }
                ],
                "steps": [
                    { "type": "simple", "status": 200, "data": "ok", "headers": { "X-Mock": "1" } }
                ]
            }
        ]
    }"#;
    sh.set_rules_json(htk).unwrap();
    let mut health_req = req.clone();
    health_req.path = "/health".into();
    assert!(sh.match_rule(&health_req).is_some());

    // Round-trip via get_rules_json, toggle enabled off/on, and transform + json-body-matching
    let htk_transform = r#"{
        "id": "root",
        "items": [
            {
                "id": "r-off",
                "type": "http",
                "activated": false,
                "matchers": [
                    { "method": 1, "type": "method", "uiType": "POST" },
                    { "type": "regex-path", "regexSource": "https:\\/\\/map.bpkp.go.id\\/api\\/v6\\/presensi?.*", "regexFlags": "" }
                ],
                "steps": [{ "type": "close-connection" }]
            },
            {
                "id": "r-on",
                "type": "http",
                "title": "Poppy - Android",
                "activated": true,
                "matchers": [
                    { "method": 1, "type": "method", "uiType": "POST" },
                    { "type": "regex-path", "regexSource": "https:\\/\\/map.bpkp.go.id\\/api\\/v6\\/presensi?.*", "regexFlags": "" },
                    { "body": { "niplama": "740004251" }, "type": "json-body-matching" }
                ],
                "steps": [{
                    "uiType": "req-res-transformer",
                    "transformRequest": {
                        "patchJsonBody": [
                            { "op": "replace", "path": "/is_fake_gps", "value": false }
                        ]
                    },
                    "transformResponse": { "replaceStatus": 201 }
                }]
            },
            {
                "id": "default-group",
                "items": [{ "id": "default-wildcard", "type": "http", "activated": true, "matchers": [], "steps": [] }]
            }
        ]
    }"#;
    sh.set_rules_json(htk_transform).unwrap();
    let exported = sh.get_rules_json();
    let mut rules_arr: Vec<serde_json::Value> = serde_json::from_str(&exported).unwrap();
    assert_eq!(rules_arr.len(), 2);
    assert_eq!(rules_arr[0]["enabled"], false);
    assert_eq!(rules_arr[1]["enabled"], true);
    assert_eq!(rules_arr[1]["title"], "Poppy - Android");

    let presensi_req = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "map.bpkp.go.id".into(),
        port: 443,
        path: "/api/v6/presensi".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: br#"{"niplama":"740004251","is_fake_gps":true}"#.to_vec(),
    };
    let matched = sh.match_rule(&presensi_req).expect("should match Poppy");
    assert_eq!(matched.title, "Poppy - Android");

    // Toggle Poppy off via native JSON round-trip
    rules_arr[1]["enabled"] = serde_json::json!(false);
    sh.set_rules_json(&serde_json::to_string(&rules_arr).unwrap()).unwrap();
    assert!(sh.match_rule(&presensi_req).is_none());

    // Toggle back on
    rules_arr[1]["enabled"] = serde_json::json!(true);
    sh.set_rules_json(&serde_json::to_string(&rules_arr).unwrap()).unwrap();
    assert!(sh.match_rule(&presensi_req).is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn auto_passthrough_tls_default_off_and_wildcard_matching() {
    let dir = temp_dir("passthrough_tls");
    let sh = Arc::new(Shared::new(&dir).unwrap());

    // Default must be OFF
    assert!(!sh.auto_passthrough_tls.load(Ordering::Relaxed));
    assert!(!sh.is_passthrough_host("example.org"));

    let fail_tls = |sh: Arc<Shared>, host: &'static str| async move {
        let (client_io, server_io) = tokio::io::duplex(16 * 1024);
        let peer: SocketAddr = "10.215.0.2:55124".parse().unwrap();
        let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
        let srv = tokio::spawn(async move {
            handle_stream(server_io, peer, Some(dst), sh, 0).await;
        });
        let empty_roots = rustls::RootCertStore::empty();
        let client_cfg = Arc::new(
            rustls::ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(empty_roots)
                .with_no_client_auth(),
        );
        let sni = rustls::pki_types::ServerName::try_from(host.to_string()).unwrap();
        let _ = tokio_rustls::TlsConnector::from(client_cfg)
            .connect(sni, client_io)
            .await;
        srv.await.unwrap();
    };

    // With auto-passthrough OFF, TLS failure must NOT add host to passthrough
    fail_tls(sh.clone(), "pinned.example.org").await;
    assert!(!sh.is_passthrough_host("pinned.example.org"));

    // Turn auto-passthrough ON via JSON config
    sh.set_passthrough_config_json(r#"{"autoTlsFailed":true,"hosts":["*.firebaseio.com"]}"#)
        .unwrap();
    assert!(sh.is_passthrough_host("map-mobile-bpkp.firebaseio.com"));
    assert!(sh.is_passthrough_host("firebaseio.com"));
    assert!(!sh.is_passthrough_host("notfirebaseio.com"));

    // Now a TLS failure must auto-add the host and bump passthroughVersion
    let v_before = sh.passthrough_version.load(Ordering::Relaxed);
    fail_tls(sh.clone(), "pinned.example.org").await;
    assert!(sh.is_passthrough_host("pinned.example.org"));
    assert!(sh.passthrough_version.load(Ordering::Relaxed) > v_before);

    let cfg: serde_json::Value = serde_json::from_str(&sh.get_passthrough_config_json()).unwrap();
    assert_eq!(cfg["autoTlsFailed"], true);
    let hosts: Vec<&str> = cfg["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(hosts.contains(&"pinned.example.org"));
    assert!(hosts.contains(&"*.firebaseio.com"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn api_location_override_rewrites_json_form_and_query() {
    use reqscope_core::model::{apply_location_override, LocationOverrideConfig};

    let cfg = LocationOverrideConfig {
        enabled: true,
        lat: -6.2088,
        lng: 106.8456,
        altitude: 15.5,
        override_altitude: true,
        override_accuracy: true,
        accuracy: 7.5,
        override_address: true,
        point_of_interest: "Kecamatan Gambir".into(),
        poi_place: "Monumen Nasional".into(),
        poi_mode: "auto".into(),
        city: "Kota Jakarta Pusat".into(),
        province: "DKI Jakarta".into(),
        address: "Jl. Medan Merdeka Barat No. 1, Gambir, Jakarta Pusat".into(),
        hosts: vec![],
    };

    // 1a. DLDK/Translok payload WITH alamat -> Auto POI picks poi_place
    let mut json_req = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "api.example.com".into(),
        port: 443,
        path: "/v1/checkin".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: br#"{
            "lat": 1.1244908,
            "long": 104.0474139,
            "altitude": 27.3,
            "accuracy": 8.03,
            "point_of_interest": "Ruko Greenland",
            "alamat": "Ruko Greenland, Blok C No. 6",
            "kota": "Kota Batam",
            "provinsi": "Kepulauan Riau",
            "other": "keep"
        }"#
        .to_vec(),
    };
    let tag = apply_location_override(&cfg, &mut json_req).expect("should rewrite JSON");
    assert!(tag.contains("lat") && tag.contains("lng") && tag.contains("altitude"));
    let v: serde_json::Value = serde_json::from_slice(&json_req.body).unwrap();
    assert_eq!(v["lat"], serde_json::json!(-6.2088));
    assert_eq!(v["long"], serde_json::json!(106.8456));
    let alt = v["altitude"].as_f64().unwrap();
    assert!((alt - 15.5).abs() <= 0.6);
    assert!(alt.fract() != 0.0);
    assert!((alt - (alt as f32) as f64).abs() < 1e-12);
    let acc = v["accuracy"].as_f64().unwrap();
    assert!((acc - 7.5).abs() <= 0.35);
    assert!(acc.fract() != 0.0);
    assert!((acc - (acc as f32) as f64).abs() < 1e-12);
    assert_eq!(v["point_of_interest"], "Monumen Nasional");
    assert_eq!(v["alamat"], "Jl. Medan Merdeka Barat No. 1, Gambir, Jakarta Pusat");
    assert_eq!(v["kota"], "Kota Jakarta Pusat");
    assert_eq!(v["provinsi"], "DKI Jakarta");
    assert_eq!(v["other"], "keep");

    // 1b. WFO payload (mode_presensi: 0) -> Auto POI picks poi_place (office/place name)
    let mut wfo_req = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "api.example.com".into(),
        port: 443,
        path: "/v1/checkin".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: br#"{"mode_presensi":0,"lat":1.12,"long":103.93,"point_of_interest":"Perwakilan BPKP","kota":"Kota Batam"}"#.to_vec(),
    };
    assert!(apply_location_override(&cfg, &mut wfo_req).is_some());
    let wfo_v: serde_json::Value = serde_json::from_slice(&wfo_req.body).unwrap();
    assert_eq!(wfo_v["point_of_interest"], "Monumen Nasional");

    // 1c. WFH payload (mode_presensi: 1, even without 'Kecamatan ' prefix like 'Sekupang') -> Auto POI picks district
    let mut wfh_req = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "api.example.com".into(),
        port: 443,
        path: "/v1/checkin".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: br#"{"mode_presensi":1,"lat":1.13,"long":103.97,"point_of_interest":"Sekupang","kota":"Kota Batam"}"#.to_vec(),
    };
    assert!(apply_location_override(&cfg, &mut wfh_req).is_some());
    let wfh_v: serde_json::Value = serde_json::from_slice(&wfh_req.body).unwrap();
    assert_eq!(wfh_v["point_of_interest"], "Kecamatan Gambir");

    // 1d. DL payload (mode_presensi: 2) -> Auto POI picks city
    let mut dl_req = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "api.example.com".into(),
        port: 443,
        path: "/v1/checkin".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: br#"{"mode_presensi":2,"lat":1.13,"long":103.97,"point_of_interest":"Kota Batam","kota":"Kota Batam"}"#.to_vec(),
    };
    assert!(apply_location_override(&cfg, &mut dl_req).is_some());
    let dl_v: serde_json::Value = serde_json::from_slice(&dl_req.body).unwrap();
    assert_eq!(dl_v["point_of_interest"], "Kota Jakarta Pusat");

    // 1d. AWS Location Service GeoJSON [lng, lat] Position array
    let mut aws_req = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "places.geo.ap-southeast-1.amazonaws.com".into(),
        port: 443,
        path: "/places/v0/indexes/test/search/position".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: br#"{"Language":"id","Position":[103.972548, 1.1309253]}"#.to_vec(),
    };
    let aws_tag = apply_location_override(&cfg, &mut aws_req).expect("should rewrite GeoJSON Position");
    assert!(aws_tag.contains("position"));
    let aws_v: serde_json::Value = serde_json::from_slice(&aws_req.body).unwrap();
    assert_eq!(aws_v["Position"][0], serde_json::json!(106.8456));
    assert_eq!(aws_v["Position"][1], serde_json::json!(-6.2088));

    // 1e. Integer position array must NOT be touched
    let mut ui_pos = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "api.example.com".into(),
        port: 443,
        path: "/v1/layout".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: br#"{"position":[1, 2]}"#.to_vec(),
    };
    assert!(apply_location_override(&cfg, &mut ui_pos).is_none());

    // 2. Non-location JSON (no lat/lng pair) must NOT be touched even if it has "alt" or "city"
    let mut non_loc = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "api.example.com".into(),
        port: 443,
        path: "/v1/profile".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: br#"{"alt": 99, "kota": "Bandung"}"#.to_vec(),
    };
    assert!(apply_location_override(&cfg, &mut non_loc).is_none());

    // 3. Query string + host filter
    let mut filtered_cfg = cfg.clone();
    filtered_cfg.hosts = vec!["*.allowed.id".into()];
    let mut q_blocked = Req {
        method: "GET".into(),
        scheme: "https".into(),
        host: "other.com".into(),
        port: 443,
        path: "/loc?lat=1.1&lng=2.2&altitude=10".into(),
        headers: vec![],
        body: vec![],
    };
    assert!(apply_location_override(&filtered_cfg, &mut q_blocked).is_none());

    let mut q_allowed = q_blocked.clone();
    q_allowed.host = "app.allowed.id".into();
    assert!(apply_location_override(&filtered_cfg, &mut q_allowed).is_some());
    assert!(q_allowed.path.contains("lat=-6.2088"));
    assert!(q_allowed.path.contains("lng=106.8456"));
    let q_alt: f64 = q_allowed
        .path
        .split("altitude=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!((q_alt - 15.5).abs() <= 0.6 && q_alt.fract() != 0.0);

    // 4. Form urlencoded body
    let mut form_req = Req {
        method: "POST".into(),
        scheme: "https".into(),
        host: "api.example.com".into(),
        port: 443,
        path: "/submit".into(),
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: b"latitude=1.0&longitude=104.0&altitude=20".to_vec(),
    };
    assert!(apply_location_override(&cfg, &mut form_req).is_some());
    let form_txt = String::from_utf8(form_req.body).unwrap();
    assert!(form_txt.contains("latitude=-6.2088"));
    assert!(form_txt.contains("longitude=106.8456"));
    let f_alt: f64 = form_txt
        .split("altitude=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!((f_alt - 15.5).abs() <= 0.6 && f_alt.fract() != 0.0);
}

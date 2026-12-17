//! Android over USB with adb, modelled on HTTP Toolkit's `android-adb` interceptor:
//! a reverse tunnel so the phone's 127.0.0.1:<port> reaches us without Wi-Fi, the
//! global HTTP proxy setting, and our CA (injected as a system CA on rooted devices,
//! otherwise copied to the phone for a manual user-CA install).
//!
//! Unlike HTTP Toolkit we don't install a companion VPN app; apps that ignore the
//! system proxy won't be captured.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TMP: &str = "/data/local/tmp";

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub serial: String,
    /// "device", "unauthorized", "offline", ...
    pub state: String,
    pub model: String,
}

impl Device {
    pub fn ready(&self) -> bool {
        self.state == "device"
    }
    pub fn label(&self) -> String {
        if self.model.is_empty() {
            self.serial.clone()
        } else {
            format!("{} ({})", self.model.replace('_', " "), self.serial)
        }
    }
}

/// What we need from our CA to set up a device.
#[derive(Clone)]
pub struct CaInfo {
    pub pem: String,
    /// Android's `<subject_hash_old>.0` file name stem.
    pub subject_hash: String,
    pub spki: String,
}

impl CaInfo {
    pub fn from_pem(pem: &str, spki: &str) -> Result<CaInfo, String> {
        use rustls::pki_types::pem::PemObject;
        let der = rustls::pki_types::CertificateDer::from_pem_slice(pem.as_bytes())
            .map_err(|e| format!("reading CA: {e}"))?;
        Ok(CaInfo {
            pem: pem.replace("\r\n", "\n"),
            subject_hash: subject_hash_old(der.as_ref())?,
            spki: spki.to_string(),
        })
    }
}

/// OpenSSL `-subject_hash_old`: MD5 of the DER subject, first 4 bytes little-endian, as hex.
/// This is the file name Android's system trust store expects.
pub fn subject_hash_old(cert_der: &[u8]) -> Result<String, String> {
    use md5::Digest;
    let (_, x) = x509_parser::parse_x509_certificate(cert_der)
        .map_err(|e| format!("parsing CA: {e}"))?;
    let d = md5::Md5::digest(x.subject().as_raw());
    Ok(format!("{:08x}", u32::from_le_bytes([d[0], d[1], d[2], d[3]])))
}

#[derive(Debug, Clone, PartialEq)]
pub enum CaTrust {
    /// Rooted: our CA is now in the system store (all apps trust it).
    System,
    /// Not rooted: the CA file is on the phone; the user installs it as a user CA.
    UserInstallNeeded { device_path: String },
}

#[derive(Debug, Clone)]
pub struct Activation {
    pub trust: CaTrust,
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------- running adb

pub fn find_adb() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "adb.exe" } else { "adb" };
    let mut candidates: Vec<PathBuf> = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .filter_map(|k| std::env::var_os(k))
        .map(|d| PathBuf::from(d).join("platform-tools").join(exe))
        .collect();
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(l).join("Android/Sdk/platform-tools").join(exe));
    }
    if let Some(h) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(&h).join("Library/Android/sdk/platform-tools").join(exe));
        candidates.push(PathBuf::from(&h).join("Android/Sdk/platform-tools").join(exe));
    }
    if let Some(p) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(p);
    }
    // Fall back to whatever `adb` is on PATH.
    let mut c = Command::new("adb");
    c.arg("version").stdout(Stdio::null()).stderr(Stdio::null());
    hide_console(&mut c);
    c.status().ok().filter(|s| s.success()).map(|_| PathBuf::from("adb"))
}

#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
}
#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}

/// Run adb with a timeout; returns stdout (+stderr when it failed).
fn run(adb: &Path, serial: Option<&str>, args: &[&str], timeout: Duration) -> Result<String, String> {
    let mut cmd = Command::new(adb);
    if let Some(s) = serial {
        cmd.args(["-s", s]);
    }
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    hide_console(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("Couldn't run adb: {e}"))?;
    // Read pipes on threads so a chatty command can't fill the pipe and stall.
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut so, &mut b);
        b
    });
    let t_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut se, &mut b);
        b
    });
    let start = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            break st;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("adb {} timed out", args.join(" ")));
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let out = String::from_utf8_lossy(&t_out.join().unwrap_or_default()).replace("\r\n", "\n");
    let err = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).replace("\r\n", "\n");
    if status.success() {
        Ok(out)
    } else {
        Err(format!("{}{}", out.trim(), if err.trim().is_empty() { String::new() } else { format!(" {}", err.trim()) })
            .trim()
            .to_string())
    }
}

fn shell(adb: &Path, serial: &str, cmd: &str) -> Result<String, String> {
    run(adb, Some(serial), &["shell", cmd], Duration::from_secs(20))
}

fn push_text(adb: &Path, serial: &str, content: &str, remote: &str) -> Result<(), String> {
    let local = std::env::temp_dir().join(format!(
        "reqscope-adb-{}-{}",
        std::process::id(),
        remote.rsplit('/').next().unwrap_or("f")
    ));
    std::fs::write(&local, content.as_bytes()).map_err(|e| format!("temp file: {e}"))?;
    let r = run(adb, Some(serial), &["push", &local.to_string_lossy(), remote], Duration::from_secs(30));
    let _ = std::fs::remove_file(&local);
    r.map(|_| ())
}

pub fn devices(adb: &Path) -> Result<Vec<Device>, String> {
    let out = run(adb, None, &["devices", "-l"], Duration::from_secs(15))?;
    Ok(parse_devices(&out))
}

fn parse_devices(out: &str) -> Vec<Device> {
    out.lines()
        .skip_while(|l| !l.starts_with("List of devices"))
        .skip(1)
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            let serial = parts.next()?.to_string();
            let state = parts.next()?.to_string();
            let model = parts
                .find_map(|p| p.strip_prefix("model:"))
                .unwrap_or("")
                .to_string();
            Some(Device { serial, state, model })
        })
        .collect()
}

// ---------------------------------------------------------------- root

/// Shell prefix that gives root, if any. Mirrors HTTP Toolkit's probe order.
fn root_prefix(adb: &Path, serial: &str) -> Option<&'static str> {
    let probe = format!("{TMP}/reqscope-root-test.sh");
    if push_text(adb, serial, "id\n", &probe).is_err() {
        return None;
    }
    let found = [("", ""), ("su -c", "quoted"), ("su root", "")]
        .into_iter()
        .find_map(|(prefix, style)| {
            let cmd = match (prefix, style) {
                ("", _) => format!("sh {probe}"),
                (p, "quoted") => format!("{p} 'sh {probe}'"),
                (p, _) => format!("{p} sh {probe}"),
            };
            shell(adb, serial, &cmd)
                .ok()
                .filter(|o| o.contains("uid=0(root)"))
                .map(|_| prefix)
        });
    let _ = shell(adb, serial, &format!("rm -f {probe}"));
    found
}

fn as_root(prefix: &str, cmd: &str) -> String {
    match prefix {
        "" => cmd.to_string(),
        "su -c" => format!("su -c '{}'", cmd.replace('\'', r"'\''")),
        p => format!("{p} {cmd}"),
    }
}

/// Mount a tmpfs copy of the system CA folder with our cert added; on Android 14+ also
/// bind it over the per-process Conscrypt APEX copy (via every zygote and app namespace).
fn inject_system_ca(adb: &Path, serial: &str, prefix: &str, ca: &CaInfo) -> Result<(), String> {
    let cert_remote = format!("{TMP}/{}.0", ca.subject_hash);
    push_text(adb, serial, &ca.pem, &cert_remote)?;
    let script = format!(
        r#"set -e
SYS=/system/etc/security/cacerts
APEX=/apex/com.android.conscrypt/cacerts
WORK={TMP}/reqscope-cacerts
# Drop any earlier overlay so we start from the real store.
for i in 1 2 3 4 5; do grep -q " $SYS " /proc/self/mountinfo || break; umount -l $SYS 2>/dev/null || break; done
for i in 1 2 3 4 5; do grep -q " $APEX " /proc/self/mountinfo 2>/dev/null || break; umount -l $APEX 2>/dev/null || break; done
rm -rf $WORK; mkdir -p $WORK; chmod 700 $WORK
if [ -d $APEX ]; then cp $APEX/* $WORK/; else cp $SYS/* $WORK/; fi
cp {cert_remote} $WORK/
mount -t tmpfs tmpfs $SYS
cp $WORK/* $SYS/
chown root:root $SYS/*
chmod 644 $SYS/*
chcon u:object_r:system_file:s0 $SYS $SYS/* 2>/dev/null || true
if [ -d $APEX ]; then
  BIND="umount -l $APEX 2>/dev/null; mount --bind $SYS $APEX"
  sh -c "$BIND"
  for Z in $(pidof zygote zygote64 2>/dev/null); do
    nsenter --mount=/proc/$Z/ns/mnt -- /bin/sh -c "$BIND" || true
    for P in $(ps -o PID= -P $Z 2>/dev/null); do
      nsenter --mount=/proc/$P/ns/mnt -- /bin/sh -c "$BIND" 2>/dev/null &
    done
  done
  wait
fi
rm -rf $WORK {cert_remote}
echo REQSCOPE_CA_OK
"#
    );
    let script_remote = format!("{TMP}/reqscope-inject.sh");
    push_text(adb, serial, &script, &script_remote)?;
    let out = run(
        adb,
        Some(serial),
        &["shell", &as_root(prefix, &format!("sh {script_remote}"))],
        Duration::from_secs(60),
    );
    let _ = shell(adb, serial, &format!("rm -f {script_remote}"));
    let out = out?;
    if out.contains("REQSCOPE_CA_OK") {
        Ok(())
    } else {
        Err(format!("CA injection didn't finish: {}", out.trim()))
    }
}

fn system_ca_present(adb: &Path, serial: &str, ca: &CaInfo) -> bool {
    let path = format!("/system/etc/security/cacerts/{}.0", ca.subject_hash);
    shell(adb, serial, &format!("cat {path} 2>/dev/null"))
        .map(|s| {
            let a: String = s.split_whitespace().collect();
            let b: String = ca.pem.split_whitespace().collect();
            !a.is_empty() && a == b
        })
        .unwrap_or(false)
}

// ---------------------------------------------------------------- activate / deactivate

/// Point the phone at ReqScope over USB. Safe to call again on an active phone.
pub fn activate(adb: &Path, serial: &str, port: u16, ca: &CaInfo) -> Result<Activation, String> {
    let mut notes = Vec::new();
    let p = port.to_string();
    run(adb, Some(serial), &["reverse", &format!("tcp:{p}"), &format!("tcp:{p}")], Duration::from_secs(15))
        .map_err(|e| format!("Couldn't open the USB tunnel (adb reverse): {e}"))?;
    notes.push(format!("USB tunnel: phone 127.0.0.1:{p} goes to this PC"));
    shell(adb, serial, &format!("settings put global http_proxy 127.0.0.1:{p}"))
        .map_err(|e| format!("Couldn't set the phone's proxy: {e}"))?;
    notes.push("Phone-wide HTTP proxy switched on".into());

    // Chrome & WebView read extra flags from these files (Chrome only on rooted or
    // debuggable builds, or with chrome://flags "Enable command line on non-rooted devices").
    let flags = format!("chrome --ignore-certificate-errors-spki-list={}", ca.spki);
    let mut wrote_flags = false;
    for v in ["chrome", "android-webview", "webview", "content-shell"] {
        if shell(adb, serial, &format!("echo '{flags}' > {TMP}/{v}-command-line && chmod 644 {TMP}/{v}-command-line")).is_ok() {
            wrote_flags = true;
        }
    }

    let trust = match root_prefix(adb, serial) {
        Some(prefix) => {
            if system_ca_present(adb, serial, ca) {
                notes.push("ReqScope CA already trusted system-wide".into());
            } else {
                inject_system_ca(adb, serial, prefix, ca)?;
                notes.push("ReqScope CA injected as a system CA (all apps trust it until reboot)".into());
            }
            for v in ["chrome", "android-webview", "webview", "content-shell"] {
                let _ = shell(adb, serial, &as_root(prefix, &format!("cp {TMP}/{v}-command-line /data/local/{v}-command-line")));
            }
            let _ = shell(adb, serial, &as_root(prefix, "am force-stop com.android.chrome"));
            CaTrust::System
        }
        None => {
            let device_path = format!("/sdcard/Download/ReqScope-CA-{}.crt", ca.subject_hash);
            push_text(adb, serial, &ca.pem, &device_path)
                .map_err(|e| format!("Couldn't copy the certificate to the phone: {e}"))?;
            notes.push(format!("Certificate copied to {device_path}"));
            if wrote_flags {
                notes.push("Chrome trust flag written (works if chrome://flags > \"Enable command line on non-rooted devices\" is on)".into());
            }
            CaTrust::UserInstallNeeded { device_path }
        }
    };
    Ok(Activation { trust, notes })
}

/// Open the phone's security settings so the user can install the CA.
pub fn open_cert_settings(adb: &Path, serial: &str) -> Result<(), String> {
    shell(adb, serial, "am start -a android.settings.SECURITY_SETTINGS").map(|_| ())
}

/// Undo `activate`: proxy off and tunnel closed. Leaves any installed CA in place.
pub fn deactivate(adb: &Path, serial: &str, port: u16) -> Result<(), String> {
    // ":0" is the value Android itself uses for "no proxy"; deleting the key alone
    // doesn't always clear the cached proxy on older releases.
    let r = shell(adb, serial, "settings put global http_proxy :0");
    let _ = run(adb, Some(serial), &["reverse", "--remove", &format!("tcp:{port}")], Duration::from_secs(10));
    r.map(|_| ())
}

/// The proxy currently set on the phone, if any.
pub fn current_proxy(adb: &Path, serial: &str) -> Option<String> {
    shell(adb, serial, "settings get global http_proxy")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "null" && s != ":0")
}

// ---------------------------------------------------------------- crash safety

/// Phones we've pointed at ReqScope. If ReqScope dies without cleaning up, the phone's
/// proxy points at a dead tunnel and it loses internet, so we remember them on disk and
/// reset them on the next start.
pub fn load_active(data_dir: &Path) -> Vec<(String, u16)> {
    std::fs::read_to_string(data_dir.join("adb-active.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_active(data_dir: &Path, active: &[(String, u16)]) {
    let path = data_dir.join("adb-active.json");
    if active.is_empty() {
        let _ = std::fs::remove_file(path);
    } else if let Ok(s) = serde_json::to_string(active) {
        let _ = std::fs::write(path, s);
    }
}

/// Reset phones left pointing at us by an earlier run. Returns what was cleaned.
pub fn cleanup_stale(data_dir: &Path) -> Vec<String> {
    let stale = load_active(data_dir);
    if stale.is_empty() {
        return Vec::new();
    }
    let mut done = Vec::new();
    if let Some(adb) = find_adb() {
        let connected = devices(&adb).unwrap_or_default();
        for (serial, port) in &stale {
            if connected.iter().any(|d| &d.serial == serial && d.ready()) {
                let ours = current_proxy(&adb, serial)
                    .map(|p| p == format!("127.0.0.1:{port}"))
                    .unwrap_or(false);
                if ours && deactivate(&adb, serial, *port).is_ok() {
                    done.push(serial.clone());
                }
            }
        }
    }
    save_active(data_dir, &[]);
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_device_list() {
        let out = "* daemon started successfully\nList of devices attached\nR5CT20MBHQR            device product:b0qxxx model:SM_S908E device:b0q transport_id:1\nemulator-5554 unauthorized transport_id:2\n\n";
        let d = parse_devices(out);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].serial, "R5CT20MBHQR");
        assert!(d[0].ready());
        assert_eq!(d[0].label(), "SM S908E (R5CT20MBHQR)");
        assert_eq!(d[1].state, "unauthorized");
        assert!(!d[1].ready());
    }

    #[test]
    fn root_command_quoting() {
        assert_eq!(as_root("", "sh x"), "sh x");
        assert_eq!(as_root("su -c", "echo 'a'"), r"su -c 'echo '\''a'\'''");
        assert_eq!(as_root("su root", "sh x"), "su root sh x");
    }
}

#[cfg(test)]
mod hash_tests {
    /// Cross-checked against `openssl x509 -subject_hash_old` on the installed HTTP Toolkit CA (0db75fbd).
    #[test]
    fn subject_hash_matches_openssl() {
        let Some(dir) = std::env::var_os("LOCALAPPDATA") else { return };
        let Ok(pem) = std::fs::read_to_string(std::path::PathBuf::from(dir).join("httptoolkit/Config/ca.pem")) else {
            return;
        };
        let ca = super::CaInfo::from_pem(&pem, "x").unwrap();
        assert_eq!(ca.subject_hash, "0db75fbd");
    }
}

/// Live check against a real phone: `REQSCOPE_TEST_SERIAL=<serial> REQSCOPE_TEST_CA=<pem>
/// REQSCOPE_TEST_ACTION=on|off cargo test live_device -- --ignored --nocapture`.
#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn live_device() {
        let serial = std::env::var("REQSCOPE_TEST_SERIAL").expect("serial");
        let adb = super::find_adb().expect("adb");
        let port: u16 = std::env::var("REQSCOPE_TEST_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(18000);
        if std::env::var("REQSCOPE_TEST_ACTION").as_deref() == Ok("stale") {
            let dir = std::env::temp_dir().join("reqscope-stale-test");
            std::fs::create_dir_all(&dir).unwrap();
            super::save_active(&dir, &[(serial.clone(), port)]);
            println!("cleaned: {:?}", super::cleanup_stale(&dir));
            println!("marker left: {}", dir.join("adb-active.json").exists());
            println!("proxy now: {:?}", super::current_proxy(&adb, &serial));
            return;
        }
        if std::env::var("REQSCOPE_TEST_ACTION").as_deref() == Ok("off") {
            super::deactivate(&adb, &serial, port).unwrap();
            println!("proxy now: {:?}", super::current_proxy(&adb, &serial));
            return;
        }
        let pem = std::fs::read_to_string(std::env::var("REQSCOPE_TEST_CA").expect("ca")).unwrap();
        let ca = super::CaInfo::from_pem(&pem, "dGVzdA==").unwrap();
        let a = super::activate(&adb, &serial, port, &ca).unwrap();
        println!("{a:#?}");
        println!("proxy now: {:?}", super::current_proxy(&adb, &serial));
    }
}

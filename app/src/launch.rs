//! Start browsers and terminals that already send their traffic through the proxy.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::model::{now_unix_ms, LOCAL_HOST};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Browser {
    Chrome,
    /// The user's normal Chrome profile (logins, extensions), restarted with the proxy.
    ChromeExisting,
    Edge,
    Brave,
    Chromium,
    Opera,
    Firefox,
    FirefoxDev,
    FirefoxNightly,
}

impl Browser {
    pub fn name(self) -> &'static str {
        match self {
            Browser::Chrome => "Chrome",
            Browser::ChromeExisting => "Existing Chrome",
            Browser::Edge => "Edge",
            Browser::Brave => "Brave",
            Browser::Chromium => "Chromium",
            Browser::Opera => "Opera",
            Browser::Firefox => "Firefox",
            Browser::FirefoxDev => "Firefox Developer Edition",
            Browser::FirefoxNightly => "Firefox Nightly",
        }
    }

    pub fn is_firefox(self) -> bool {
        matches!(self, Browser::Firefox | Browser::FirefoxDev | Browser::FirefoxNightly)
    }

    /// Short folder-safe name for profile directories.
    fn slug(self) -> &'static str {
        match self {
            Browser::Chrome => "chrome",
            Browser::ChromeExisting => "chrome-existing",
            Browser::Edge => "edge",
            Browser::Brave => "brave",
            Browser::Chromium => "chromium",
            Browser::Opera => "opera",
            Browser::Firefox => "firefox",
            Browser::FirefoxDev => "firefox-dev",
            Browser::FirefoxNightly => "firefox-nightly",
        }
    }

    fn candidates(self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
        let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(|k| env(k))
            .collect();
        let rel: &[&str] = match self {
            Browser::Chrome | Browser::ChromeExisting => &["Google/Chrome/Application/chrome.exe"],
            Browser::Edge => &["Microsoft/Edge/Application/msedge.exe"],
            Browser::Brave => &["BraveSoftware/Brave-Browser/Application/brave.exe"],
            Browser::Chromium => &["Chromium/Application/chrome.exe"],
            Browser::Opera => &["Programs/Opera/opera.exe", "Opera/opera.exe"],
            Browser::Firefox => &["Mozilla Firefox/firefox.exe"],
            Browser::FirefoxDev => &["Firefox Developer Edition/firefox.exe"],
            Browser::FirefoxNightly => &["Firefox Nightly/firefox.exe"],
        };
        for r in &roots {
            for p in rel {
                out.push(r.join(p));
            }
        }
        // macOS and Linux
        let mac = match self {
            Browser::Chrome | Browser::ChromeExisting => "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            Browser::Edge => "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            Browser::Brave => "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            Browser::Chromium => "/Applications/Chromium.app/Contents/MacOS/Chromium",
            Browser::Opera => "/Applications/Opera.app/Contents/MacOS/Opera",
            Browser::Firefox => "/Applications/Firefox.app/Contents/MacOS/firefox",
            Browser::FirefoxDev => "/Applications/Firefox Developer Edition.app/Contents/MacOS/firefox",
            Browser::FirefoxNightly => "/Applications/Firefox Nightly.app/Contents/MacOS/firefox",
        };
        out.push(PathBuf::from(mac));
        let unix: &[&str] = match self {
            Browser::Chrome | Browser::ChromeExisting => &["/usr/bin/google-chrome", "/usr/bin/google-chrome-stable"],
            Browser::Edge => &["/usr/bin/microsoft-edge"],
            Browser::Brave => &["/usr/bin/brave-browser"],
            Browser::Chromium => &["/usr/bin/chromium", "/usr/bin/chromium-browser"],
            Browser::Opera => &["/usr/bin/opera"],
            Browser::Firefox => &["/usr/bin/firefox"],
            Browser::FirefoxDev => &["/usr/bin/firefox-developer-edition"],
            Browser::FirefoxNightly => &["/usr/bin/firefox-nightly"],
        };
        out.extend(unix.iter().map(PathBuf::from));
        out
    }

    pub fn find(self) -> Option<PathBuf> {
        self.candidates().into_iter().find(|p| p.is_file())
    }
}

#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}

fn fresh_profile(data_dir: &Path, name: &str) -> Result<PathBuf, String> {
    let dir = data_dir
        .join("profiles")
        .join(format!("{name}-{}", now_unix_ms()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make a profile folder: {e}"))?;
    Ok(dir)
}

pub fn launch_browser(
    b: Browser,
    port: u16,
    data_dir: &Path,
    spki_fingerprint: Option<&str>,
) -> Result<(), String> {
    let exe = b
        .find()
        .ok_or_else(|| format!("{} doesn't seem to be installed", b.name()))?;
    let start = format!("http://{LOCAL_HOST}/");
    let profile = if b == Browser::ChromeExisting {
        // Chrome ignores new command-line flags when it's already running: the window would
        // open in the running process without the proxy. HTTP Toolkit force-restarts it; we
        // ask instead, so no tabs get killed.
        if is_process_running("chrome.exe") {
            return Err(
                "Chrome is already running. Close every Chrome window (and check the tray), then try again so it can restart with the proxy."
                    .into(),
            );
        }
        existing_chrome_profile()
            .ok_or_else(|| "Couldn't find your Chrome profile folder".to_string())?
    } else {
        fresh_profile(data_dir, b.slug())?
    };
    let mut cmd = Command::new(&exe);
    if b.is_firefox() {
        let prefs = format!(
            r#"user_pref("network.proxy.type", 1);
user_pref("network.proxy.http", "127.0.0.1");
user_pref("network.proxy.http_port", {port});
user_pref("network.proxy.ssl", "127.0.0.1");
user_pref("network.proxy.ssl_port", {port});
user_pref("network.proxy.share_proxy_settings", true);
user_pref("network.proxy.allow_hijacking_localhost", true);
user_pref("network.proxy.no_proxies_on", "");
user_pref("security.enterprise_roots.enabled", true);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("network.http.http3.enable", false);
"#
        );
        std::fs::write(profile.join("user.js"), prefs)
            .map_err(|e| format!("Couldn't write Firefox settings: {e}"))?;
        cmd.arg("-profile")
            .arg(&profile)
            .arg("-no-remote")
            .arg("-new-instance")
            .arg(&start);
    } else {
        cmd.arg(format!("--proxy-server=http://127.0.0.1:{port}"))
            .arg("--proxy-bypass-list=<-loopback>");
        if let Some(spki) = spki_fingerprint.filter(|s| !s.is_empty()) {
            cmd.arg(format!("--ignore-certificate-errors-spki-list={spki}"));
        } else {
            cmd.arg("--ignore-certificate-errors");
        }
        if b != Browser::ChromeExisting {
            // Suppresses the "unsupported flag" bar; only for throwaway profiles.
            cmd.arg("--test-type");
        }
        cmd.arg("--disable-quic")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-background-networking")
            // From HTTP Toolkit's Chromium launcher: cut update/optimisation noise from the capture.
            // Both flags are also needed for the existing profile: Chrome only honours
            // --ignore-certificate-errors-spki-list when --user-data-dir is passed explicitly.
            .arg("--disable-features=ChromeWhatsNewUI,SidePanelPinning,OptimizationGuideModelDownloading,OptimizationHintsFetching,OptimizationTargetPrediction,OptimizationHints")
            .args(if b == Browser::Brave {
                vec![]
            } else {
                vec![
                    "--component-updater=url-source=http://disabled-chromium-update.localhost:0".to_string(),
                    "--check-for-update-interval=31536000".to_string(),
                ]
            })
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(&start);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't start {}: {e}", b.name()))
}

fn existing_chrome_profile() -> Option<PathBuf> {
    #[cfg(windows)]
    let p = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Google/Chrome/User Data"));
    #[cfg(target_os = "macos")]
    let p = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Application Support/Google/Chrome"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let p = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/google-chrome"));
    p.filter(|p| p.is_dir())
}

fn is_process_running(image: &str) -> bool {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("tasklist");
        cmd.args(["/FI", &format!("IMAGENAME eq {image}"), "/NH"]);
        hide_console(&mut cmd);
        cmd.output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .to_ascii_lowercase()
                    .contains(&image.to_ascii_lowercase())
            })
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let name = image.trim_end_matches(".exe");
        #[cfg(target_os = "macos")]
        let name = if name == "chrome" { "Google Chrome" } else { name };
        Command::new("pgrep")
            .args(["-x", name])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

pub fn proxy_env(port: u16, cert: Option<&Path>) -> Vec<(String, String)> {
    let url = format!("http://127.0.0.1:{port}");
    // Same set HTTP Toolkit's terminal interceptor exports (terminal-env-overrides.js).
    let mut v: Vec<(String, String)> = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "http_proxy",
        "https_proxy",
        "WS_PROXY",
        "WSS_PROXY",
        "GLOBAL_AGENT_HTTP_PROXY",
        "CGI_HTTP_PROXY",
        "npm_config_proxy",
        "npm_config_https_proxy",
    ]
    .iter()
    .map(|k| (k.to_string(), url.clone()))
    .collect();
    v.push(("NO_PROXY".into(), String::new()));
    v.push(("REQSCOPE_ACTIVE".into(), "true".into()));
    if let Some(c) = cert {
        let c = c.display().to_string();
        for k in [
            "SSL_CERT_FILE",
            "NODE_EXTRA_CA_CERTS",
            "REQUESTS_CA_BUNDLE",
            "CURL_CA_BUNDLE",
            "GIT_SSL_CAINFO",
            "DENO_CERT",
            "AWS_CA_BUNDLE",
            "CARGO_HTTP_CAINFO",
            "PERL_LWP_SSL_CA_FILE",
        ] {
            v.push((k.into(), c.clone()));
        }
    }
    v
}

pub fn launch_terminal(port: u16, cert: Option<&Path>) -> Result<(), String> {
    let env = proxy_env(port, cert);
    #[cfg(windows)]
    {
        let msg = format!(
            "echo. & echo   Traffic from this window goes through ReqScope (127.0.0.1:{port}). & echo   Tip: with Windows curl.exe for HTTPS, add --ssl-no-revoke (Node/Python/Git work automatically). & echo."
        );
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "ReqScope terminal", "cmd", "/K", &msg]);
        cmd.envs(env);
        hide_console(&mut cmd);
        return cmd
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Couldn't open a terminal: {e}"));
    }
    #[cfg(target_os = "macos")]
    {
        let exports: String = env
            .iter()
            .map(|(k, v)| format!("export {k}='{v}'; "))
            .collect();
        let script = format!(
            "tell application \"Terminal\" to do script \"{}echo Traffic goes through ReqScope\"",
            exports.replace('"', "\\\"")
        );
        return Command::new("osascript")
            .args(["-e", &script])
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Couldn't open Terminal: {e}"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for t in ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"] {
            let mut cmd = Command::new(t);
            cmd.envs(env.clone());
            if cmd.spawn().is_ok() {
                return Ok(());
            }
        }
        Err("Couldn't find a terminal program to open".into())
    }
}

/// Text to paste into an already-open terminal.
pub fn paste_commands(port: u16, cert: Option<&Path>) -> (String, String, String) {
    let env = proxy_env(port, cert);
    let cmd = env
        .iter()
        .map(|(k, v)| format!("set \"{k}={v}\""))
        .collect::<Vec<_>>()
        .join("\n");
    let ps = env
        .iter()
        .map(|(k, v)| format!("$env:{k} = \"{v}\""))
        .collect::<Vec<_>>()
        .join("\n");
    let sh = env
        .iter()
        .map(|(k, v)| format!("export {k}=\"{v}\""))
        .collect::<Vec<_>>()
        .join("\n");
    (cmd, ps, sh)
}

/// Ask the OS to trust our certificate for the current user.
pub fn trust_certificate(cert: &Path) -> Result<String, String> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("certutil");
        cmd.args(["-user", "-addstore", "Root"]).arg(cert);
        hide_console(&mut cmd);
        let out = cmd
            .output()
            .map_err(|e| format!("Couldn't run certutil: {e}"))?;
        if out.status.success() {
            Ok("Certificate trusted for your Windows account. Restart apps so they pick it up.".into())
        } else {
            Err(format!(
                "Windows didn't add the certificate: {}",
                String::from_utf8_lossy(&out.stdout).trim()
            ))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = cert;
        Err("Automatic trust is only available on Windows. Use the saved certificate file with your system's keychain.".into())
    }
}

pub fn open_folder(p: &Path) {
    #[cfg(windows)]
    let _ = Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(p).spawn();
}

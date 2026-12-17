//! "Modify" page: rules that mock, transform, delay, pause or block matching traffic.
//!
//! Layout follows HTTP Toolkit's Modify page: rules run top to bottom, the first enabled
//! match wins, everything else passes through. Each rule card has a WHEN panel (method,
//! URL matcher and any number of extra conditions) and a THEN panel (what to do).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};

use super::{bold_font, bold_text, card_shadow, chip, draw_icon, icon_button, Icon, Pal};
use crate::model::*;
use crate::App;

type FileSlot = Arc<Mutex<Option<(u64, Result<PathBuf, String>)>>>;

pub struct MockState {
    pub rules: Vec<Rule>,
    saved: Vec<Rule>,
    pub expanded: HashSet<u64>,
    next_id: u64,
    import_slot: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    import_busy: bool,
    /// Result of a "Browse…" click for a file-response rule: (rule id, path).
    file_slot: FileSlot,
    search: String,
    test_method: String,
    test_url: String,
    confirm_clear: bool,
}

impl MockState {
    pub fn new(mut rules: Vec<Rule>) -> Self {
        for r in &mut rules {
            r.normalize();
        }
        let next_id = rules.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        // Dev aid for screenshots: open every rule card.
        let expanded = if std::env::args().any(|a| a == "--expand-rules") {
            rules.iter().map(|r| r.id).collect()
        } else {
            HashSet::new()
        };
        MockState {
            saved: rules.clone(),
            rules,
            expanded,
            next_id,
            import_slot: Arc::new(Mutex::new(None)),
            import_busy: false,
            file_slot: Arc::new(Mutex::new(None)),
            search: String::new(),
            test_method: "GET".into(),
            test_url: String::new(),
            confirm_clear: false,
        }
    }

    pub fn is_dirty(&self) -> bool {
        serde_json::to_string(&self.rules).ok() != serde_json::to_string(&self.saved).ok()
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn insert_new(&mut self, mut rule: Rule) {
        rule.id = self.take_id();
        self.expanded.insert(rule.id);
        self.rules.insert(0, rule);
    }

    pub fn add_from_req(&mut self, req: &Req) {
        let mut rule = blank_rule();
        rule.method = req.method.clone();
        rule.kind = MatchKind::UrlExact;
        rule.pattern = req.url();
        rule.action = Action::PauseResponse;
        self.insert_new(rule);
    }

    pub fn import_from_path(&mut self, path: &std::path::Path) -> Result<usize, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        let mut imported = parse_rules_file(&text, self.next_id)?;
        let count = imported.len();
        if count == 0 {
            return Err("No user rules found in that file".into());
        }
        for r in &mut imported {
            r.normalize();
        }
        self.next_id = imported.iter().map(|r| r.id).max().unwrap_or(self.next_id) + 1;
        // Replace the untouched default example rule if it's the only one present.
        if self.rules.len() == 1
            && !self.rules[0].enabled
            && self.rules[0].title == "Example: fake a JSON reply"
        {
            self.rules.clear();
        }
        self.rules.extend(imported);
        Ok(count)
    }
}

fn blank_rule() -> Rule {
    Rule {
        id: 0,
        enabled: true,
        title: String::new(),
        method: "ANY".into(),
        kind: MatchKind::UrlContains,
        pattern: String::new(),
        websocket: false,
        json_body_match: String::new(),
        conditions: Vec::new(),
        action: Action::Passthrough,
    }
}

fn transform(f: impl FnOnce(&mut Action)) -> Action {
    let mut a = Action::Transform {
        req_json_patch: String::new(),
        resp_status: 0,
        resp_json_patch: String::new(),
        req_headers: String::new(),
        req_find: String::new(),
        req_replace: String::new(),
        req_regex: false,
        resp_headers: String::new(),
        resp_find: String::new(),
        resp_replace: String::new(),
        resp_regex: false,
    };
    f(&mut a);
    a
}

/// Ready-made starting points, shown in the "Start from a template" menu.
fn templates() -> Vec<(&'static str, Rule)> {
    let mk = |title: &str, method: &str, kind: MatchKind, pattern: &str, action: Action| Rule {
        title: title.into(),
        method: method.into(),
        kind,
        pattern: pattern.into(),
        action,
        ..blank_rule()
    };
    vec![
        (
            "Mock a JSON API response",
            mk(
                "Mock JSON API",
                "GET",
                MatchKind::UrlContains,
                "/api/example",
                Action::Respond {
                    status: 200,
                    headers: "Content-Type: application/json".into(),
                    body: "{\n  \"ok\": true,\n  \"items\": []\n}".into(),
                },
            ),
        ),
        (
            "Return a server error (500)",
            mk(
                "Simulate server error",
                "ANY",
                MatchKind::UrlContains,
                "/api/",
                Action::Respond {
                    status: 500,
                    headers: "Content-Type: application/json".into(),
                    body: "{\n  \"error\": \"Internal Server Error\"\n}".into(),
                },
            ),
        ),
        (
            "Serve a local file",
            mk(
                "Serve local file",
                "GET",
                MatchKind::UrlContains,
                "/app.js",
                Action::RespondFile {
                    status: 200,
                    headers: String::new(),
                    path: String::new(),
                },
            ),
        ),
        (
            "Add or replace a request header",
            mk(
                "Inject auth header",
                "ANY",
                MatchKind::HostIs,
                "api.example.com",
                transform(|a| {
                    if let Action::Transform { req_headers, .. } = a {
                        *req_headers = "Authorization: Bearer test-token".into();
                    }
                }),
            ),
        ),
        (
            "Rewrite text in responses",
            mk(
                "Rewrite response text",
                "ANY",
                MatchKind::UrlContains,
                "example.com",
                transform(|a| {
                    if let Action::Transform { resp_find, resp_replace, .. } = a {
                        *resp_find = "Example Domain".into();
                        *resp_replace = "Rewritten by ReqScope".into();
                    }
                }),
            ),
        ),
        (
            "Patch a JSON response",
            mk(
                "Patch JSON response",
                "GET",
                MatchKind::UrlContains,
                "/api/",
                transform(|a| {
                    if let Action::Transform { resp_json_patch, .. } = a {
                        *resp_json_patch =
                            "[\n  {\"op\": \"replace\", \"path\": \"/premium\", \"value\": true}\n]"
                                .into();
                    }
                }),
            ),
        ),
        (
            "Send requests to another host",
            mk(
                "Redirect to staging",
                "ANY",
                MatchKind::HostIs,
                "api.example.com",
                Action::Forward {
                    target: "https://staging.example.com".into(),
                },
            ),
        ),
        (
            "Simulate a slow network (3 s)",
            mk("Slow network", "ANY", MatchKind::Anything, "", Action::Delay { ms: 3000 }),
        ),
        (
            "Breakpoint: edit responses by hand",
            mk(
                "Edit responses",
                "ANY",
                MatchKind::UrlContains,
                "/api/",
                Action::PauseResponse,
            ),
        ),
        (
            "Block requests (close connection)",
            mk(
                "Block trackers",
                "ANY",
                MatchKind::UrlRegex,
                r"(google-analytics|doubleclick)\.",
                Action::Close,
            ),
        ),
    ]
}

enum Op {
    Up(usize),
    Down(usize),
    Remove(usize),
    Duplicate(usize),
    Toggle(usize),
    ToggleExpand(u64),
    Browse(u64),
}

fn pick_file(title: &str, filter: &str) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = '{}'; $d.Filter = '{}'; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ Write-Output $d.FileName }}",
            title.replace('\'', "''"),
            filter.replace('\'', "''")
        );
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("Couldn't open file dialog: {e}"))?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s.is_empty() {
            return Err(String::new());
        }
        Ok(PathBuf::from(s))
    }
    #[cfg(not(windows))]
    {
        let _ = (title, filter);
        Err("Type the file path instead (no file dialog on this platform).".into())
    }
}

// ---------------------------------------------------------------- summaries & colours

fn method_color(p: &Pal, m: &str) -> Color32 {
    match m {
        "GET" => p.info,
        "POST" => p.ok,
        "PUT" | "PATCH" => p.warn,
        "DELETE" => p.bad,
        _ => p.dim,
    }
}

fn action_color(p: &Pal, a: &Action) -> Color32 {
    match a {
        Action::Respond { .. } | Action::RespondFile { .. } => p.ok,
        Action::Transform { .. } => p.info,
        Action::Forward { .. } | Action::Delay { .. } => p.blue_hover,
        Action::PauseRequest | Action::PauseResponse | Action::PauseBoth => p.warn,
        Action::Close | Action::Timeout => p.bad,
        Action::Passthrough => p.dim,
    }
}

fn match_summary(r: &Rule) -> String {
    let pat = r.pattern.trim();
    match r.kind {
        MatchKind::Anything => "any URL".into(),
        MatchKind::UrlRegex => format!("/{pat}/"),
        MatchKind::UrlContains if pat.is_empty() => "any URL".into(),
        MatchKind::UrlContains => format!("*{pat}*"),
        MatchKind::UrlExact => pat.to_string(),
        MatchKind::HostIs => format!("host {pat}"),
        MatchKind::PathStarts => format!("{pat}*"),
    }
}

fn action_summary(a: &Action) -> String {
    match a {
        Action::Passthrough => "Pass through".into(),
        Action::Respond { status, .. } => format!("Reply {status} {}", reason_phrase(*status)),
        Action::RespondFile { path, .. } if path.trim().is_empty() => {
            "Reply with a file (none picked)".into()
        }
        Action::RespondFile { status, path, .. } => {
            let name = std::path::Path::new(path.trim())
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path.as_str());
            format!("Reply {status} with {name}")
        }
        Action::Transform {
            req_json_patch,
            resp_status,
            resp_json_patch,
            req_headers,
            req_find,
            resp_headers,
            resp_find,
            ..
        } => {
            let mut parts = Vec::new();
            if !req_headers.trim().is_empty() {
                parts.push("req headers");
            }
            if !req_find.is_empty() {
                parts.push("req body");
            }
            if !req_json_patch.trim().is_empty() {
                parts.push("req JSON");
            }
            if *resp_status >= 100 {
                parts.push("status");
            }
            if !resp_headers.trim().is_empty() {
                parts.push("resp headers");
            }
            if !resp_find.is_empty() {
                parts.push("resp body");
            }
            if !resp_json_patch.trim().is_empty() {
                parts.push("resp JSON");
            }
            if parts.is_empty() {
                "Transform (nothing set yet)".into()
            } else {
                format!("Transform {}", parts.join(", "))
            }
        }
        Action::Forward { target } => format!("Forward to {target}"),
        Action::Delay { ms } => format!("Delay {ms} ms"),
        Action::PauseRequest => "Pause request".into(),
        Action::PauseResponse => "Pause response".into(),
        Action::PauseBoth => "Pause request + response".into(),
        Action::Close => "Close connection".into(),
        Action::Timeout => "Time out".into(),
    }
}

/// Problems that stop a rule from ever matching or acting as intended.
fn rule_problems(r: &Rule) -> Vec<String> {
    let mut v = Vec::new();
    match r.kind {
        MatchKind::UrlRegex => {
            if let Err(e) = regex::Regex::new(&r.pattern.trim().replace("\\/", "/")) {
                v.push(format!("URL regex is invalid: {}", short_regex_error(&e)));
            }
        }
        MatchKind::Anything | MatchKind::UrlContains => {}
        _ if r.pattern.trim().is_empty() => v.push("The URL matcher is empty".into()),
        _ => {}
    }
    for c in &r.conditions {
        if let Some(e) = c.problem() {
            v.push(format!("Condition \"{}\": {e}", c.label()));
        }
    }
    match &r.action {
        Action::RespondFile { path, .. } => {
            if path.trim().is_empty() {
                v.push("No file picked to reply with".into());
            } else if !std::path::Path::new(path.trim()).is_file() {
                v.push(format!("File not found: {}", path.trim()));
            }
        }
        Action::Transform {
            req_json_patch,
            resp_json_patch,
            req_find,
            req_regex,
            resp_find,
            resp_regex,
            ..
        } => {
            for (label, t) in [("Request", req_json_patch), ("Response", resp_json_patch)] {
                if !t.trim().is_empty()
                    && serde_json::from_str::<Vec<serde_json::Value>>(t.trim()).is_err()
                {
                    v.push(format!("{label} JSON patch isn't a valid JSON array"));
                }
            }
            for (label, f, re) in [("Request", req_find, req_regex), ("Response", resp_find, resp_regex)] {
                if *re && !f.is_empty() {
                    if let Err(e) = regex::Regex::new(f) {
                        v.push(format!("{label} find regex is invalid: {}", short_regex_error(&e)));
                    }
                }
            }
        }
        Action::Forward { target } if parse_url(&if target.contains("://") {
            target.clone()
        } else {
            format!("http://{target}")
        })
        .is_none() =>
        {
            v.push("Forward target isn't a valid address".into())
        }
        _ => {}
    }
    v
}

fn ago(ms: u64) -> String {
    let secs = now_unix_ms().saturating_sub(ms) / 1000;
    match secs {
        0..=4 => "just now".into(),
        5..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        _ => format!("{}h ago", secs / 3600),
    }
}

// ---------------------------------------------------------------- page

fn save(app: &mut App) {
    *app.sh.rules.write().unwrap() = app.mock.rules.clone();
    app.sh.save_rules();
    app.mock.saved = app.mock.rules.clone();
    app.toast("Rules saved and active");
}

/// Borderless HTTP Toolkit header icon button (lighterBlue #6284fa when enabled).
fn header_icon_btn(
    ui: &mut egui::Ui,
    p: &Pal,
    icon: Icon,
    enabled: bool,
    tip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(36.0, 34.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), p.card);
    }
    let col = if enabled {
        if resp.hovered() {
            Color32::WHITE
        } else {
            p.blue_hover
        }
    } else {
        p.dim.gamma_multiply(0.45)
    };
    draw_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
        icon,
        col,
        1.75,
    );
    let resp = resp.on_hover_text(tip);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Pill on/off switch. Returns true when clicked.
fn switch(ui: &mut egui::Ui, p: &Pal, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 18.0), Sense::click());
    let t = ui.ctx().animate_bool_responsive(resp.id, on);
    let bg = if on { p.ok } else { p.border_strong };
    ui.painter().rect_filled(rect, CornerRadius::same(9), bg);
    let x = egui::lerp(rect.left() + 9.0..=rect.right() - 9.0, t);
    ui.painter().circle_filled(Pos2::new(x, rect.center().y), 6.5, Color32::WHITE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if on { "Enabled — click to disable" } else { "Disabled — click to enable" })
        .clicked()
}

pub fn show(app: &mut App, ctx: &egui::Context, p: &Pal) {
    // Background file-picker results.
    let picked = app.mock.import_slot.lock().unwrap().take();
    if let Some(res) = picked {
        app.mock.import_busy = false;
        match res {
            Ok(path) => match app.mock.import_from_path(&path) {
                Ok(n) => app.toast(format!("Imported {n} rules — Save to activate them")),
                Err(e) => app.toast(e),
            },
            Err(e) if !e.is_empty() => app.toast(e),
            Err(_) => {}
        }
    }
    let picked_file = app.mock.file_slot.lock().unwrap().take();
    if let Some((id, res)) = picked_file {
        match res {
            Ok(path) => {
                if let Some(Action::RespondFile { path: pth, .. }) =
                    app.mock.rules.iter_mut().find(|r| r.id == id).map(|r| &mut r.action)
                {
                    *pth = path.display().to_string();
                }
            }
            Err(e) if !e.is_empty() => app.toast(e),
            Err(_) => {}
        }
    }

    // Drag & drop .htkrules / .json files anywhere on the window.
    let dropped: Vec<PathBuf> =
        ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
    for path in dropped {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file").to_string();
        match app.mock.import_from_path(&path) {
            Ok(n) => app.toast(format!("Imported {n} rules from {name} — Save to activate them")),
            Err(e) => app.toast(e),
        }
    }

    let dirty = app.mock.is_dirty();
    if dirty && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
        save(app);
    }
    let dirty = app.mock.is_dirty();
    let hits = app.sh.rule_hits.lock().unwrap().clone();
    if !hits.is_empty() {
        // Keep "x s ago" fresh without spinning.
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }

    // Which rule would a test request hit?
    let test_hit: Option<Result<usize, ()>> = {
        let url = app.mock.test_url.trim();
        if url.is_empty() {
            None
        } else {
            let full = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
            parse_url(&full).map(|(scheme, host, port, path)| {
                let req = Req {
                    method: app.mock.test_method.clone(),
                    scheme,
                    host,
                    port,
                    path,
                    headers: Vec::new(),
                    body: Vec::new(),
                };
                app.mock.rules.iter().position(|r| r.matches(&req, false)).ok_or(())
            })
        }
    };

    let mut op = None;
    let total = app.mock.rules.len();
    let active = app.mock.rules.iter().filter(|r| r.enabled).count();

    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.bg).inner_margin(Margin::symmetric(36, 24)))
        .show(ctx, |ui| {
            // ---------------------------------------------------------------- header (matches httptoolkit-ui ModifyPageHeader)
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(bold_text("Transform & Mock HTTP", 34.0, p.text));
                        ui.add_space(10.0);
                        chip(ui, &format!("{active} of {total} active"), if active > 0 { p.ok } else { p.dim });
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // Save changes button (#2d4cbd when dirty, muted grey when clean)
                    let (srect, sresp) = ui.allocate_exact_size(
                        Vec2::new(152.0, 38.0),
                        if dirty { Sense::click() } else { Sense::hover() },
                    );
                    let fill = if !dirty {
                        Color32::from_rgb(0x6E, 0x71, 0x7B)
                    } else if sresp.hovered() {
                        p.blue_hover
                    } else {
                        p.blue
                    };
                    ui.painter().rect_filled(srect, CornerRadius::same(4), fill);
                    let fg = if dirty { Color32::WHITE } else { Color32::from_rgb(0xD8, 0xDA, 0xE0) };
                    draw_icon(
                        ui.painter(),
                        Rect::from_center_size(Pos2::new(srect.min.x + 22.0, srect.center().y), Vec2::splat(15.0)),
                        Icon::Save,
                        fg,
                        1.6,
                    );
                    ui.painter().text(
                        Pos2::new(srect.min.x + 38.0, srect.center().y),
                        Align2::LEFT_CENTER,
                        "Save changes",
                        bold_font(14.0),
                        fg,
                    );
                    if dirty
                        && sresp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Save all rule changes (Ctrl+S)")
                            .clicked()
                    {
                        save(app);
                    }
                    ui.add_space(6.0);
                    if header_icon_btn(ui, p, Icon::Undo, dirty, "Revert changes since the last save").clicked() {
                        app.mock.rules = app.mock.saved.clone();
                        app.toast("Unsaved edits discarded");
                    }
                    if header_icon_btn(ui, p, Icon::Export, total > 0, "Export rules as .htkrules (compatible with HTTP Toolkit)").clicked() {
                        let path = export_dir().join(format!("reqscope-rules-{}.htkrules", now_unix_ms() / 1000));
                        let exported = export_htkrules(&app.mock.rules);
                        match serde_json::to_string_pretty(&exported).ok().and_then(|s| std::fs::write(&path, s).ok()) {
                            Some(_) => app.toast(format!("Exported to {}", path.display())),
                            None => app.toast("Couldn't export rules"),
                        }
                    }
                    if header_icon_btn(ui, p, Icon::Folder, !app.mock.import_busy, "Import .htkrules or .json rules (or drag & drop a file)").clicked() {
                        app.mock.import_busy = true;
                        let slot = app.mock.import_slot.clone();
                        let sh = app.sh.clone();
                        std::thread::spawn(move || {
                            let res = pick_file(
                                "Import HTTP Toolkit (.htkrules) or ReqScope (.json) rules",
                                "Rule files (*.htkrules;*.json)|*.htkrules;*.json|All files (*.*)|*.*",
                            );
                            *slot.lock().unwrap() = Some(res);
                            sh.repaint();
                        });
                    }
                    if header_icon_btn(ui, p, Icon::Trash, total > 0, "Clear all rules").clicked() {
                        app.mock.confirm_clear = true;
                    }
                });
            });

            if app.mock.confirm_clear {
                ui.add_space(8.0);
                Frame::new()
                    .fill(p.bad.gamma_multiply(0.14))
                    .stroke(Stroke::new(1.0_f32, p.bad.gamma_multiply(0.5)))
                    .corner_radius(4)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Remove all rules? (Click Save changes afterwards to apply)");
                            if ui.button(RichText::new("Clear all").color(p.bad).strong()).clicked() {
                                app.mock.rules.clear();
                                app.mock.expanded.clear();
                                app.mock.confirm_clear = false;
                            }
                            if ui.button("Cancel").clicked() {
                                app.mock.confirm_clear = false;
                            }
                        });
                    });
            }

            // Unsaved-changes banner
            if dirty {
                ui.add_space(10.0);
                Frame::new()
                    .fill(p.warn.gamma_multiply(0.14))
                    .stroke(Stroke::new(1.0_f32, p.warn.gamma_multiply(0.5)))
                    .corner_radius(4)
                    .inner_margin(Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Unsaved changes — live traffic still uses the last saved rules. Press Ctrl+S or Save changes.")
                                    .color(p.text),
                            );
                        });
                    });
            }

            ui.add_space(12.0);

            // ---------------------------------------------------------------- toolbar
            Frame::new()
                .fill(p.card_alt)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(4)
                .inner_margin(Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        draw_search_icon(ui, p);
                        ui.add(
                            egui::TextEdit::singleline(&mut app.mock.search)
                                .hint_text(RichText::new("Filter rules").color(p.dim))
                                .desired_width(190.0),
                        );
                        ui.add_space(14.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.label(RichText::new("Test a URL").color(p.dim));
                        egui::ComboBox::from_id_salt("test-method")
                            .width(78.0)
                            .selected_text(app.mock.test_method.as_str())
                            .show_ui(ui, |ui| {
                                for m in METHODS.iter().skip(1) {
                                    ui.selectable_value(&mut app.mock.test_method, m.to_string(), *m);
                                }
                            });
                        let w = (ui.available_width() - 260.0).max(160.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut app.mock.test_url)
                                .hint_text(RichText::new("https://api.example.com/users?id=1").color(p.dim))
                                .font(egui::TextStyle::Monospace)
                                .desired_width(w),
                        );
                        match &test_hit {
                            None => {}
                            Some(Ok(i)) => {
                                chip(ui, &format!("matches rule #{}", i + 1), p.ok)
                                    .on_hover_text("This request would be handled by that rule (unsaved edits included). Header/body conditions are tested against an empty request.");
                            }
                            Some(Err(())) => {
                                chip(ui, "no rule matches: passes through", p.dim);
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Collapse all").clicked() {
                                app.mock.expanded.clear();
                            }
                            if ui.small_button("Expand all").clicked() {
                                app.mock.expanded = app.mock.rules.iter().map(|r| r.id).collect();
                            }
                        });
                    });
                });

            ui.add_space(10.0);

            // ---------------------------------------------------------------- add bar (elevated HTTP Toolkit card)
            ui.horizontal(|ui| {
                let tpl_w = 186.0;
                let add_w = (ui.available_width() - tpl_w - ui.spacing().item_spacing.x - 4.0).max(200.0);
                let (add_rect, add_resp) = ui.allocate_exact_size(Vec2::new(add_w, 44.0), Sense::click());
                let hov = add_resp.hovered();
                ui.painter().add(card_shadow(p).as_shape(add_rect, CornerRadius::same(4)));
                ui.painter().rect(
                    add_rect,
                    CornerRadius::same(4),
                    if hov { p.card_hover } else { p.card },
                    Stroke::new(
                        1.0_f32,
                        if hov {
                            p.blue_hover
                        } else if p.dark {
                            Color32::from_rgba_unmultiplied(0, 0, 0, 65)
                        } else {
                            p.border
                        },
                    ),
                    StrokeKind::Inside,
                );
                let label = "Add a new rule to rewrite requests or responses";
                let galley = ui.painter().layout_no_wrap(label.into(), bold_font(14.5), p.text);
                let total_w = 18.0 + 8.0 + galley.size().x;
                let start_x = add_rect.center().x - total_w * 0.5;
                draw_icon(
                    ui.painter(),
                    Rect::from_center_size(Pos2::new(start_x + 9.0, add_rect.center().y), Vec2::splat(15.0)),
                    Icon::Plus,
                    p.text,
                    2.0,
                );
                ui.painter().galley(
                    Pos2::new(start_x + 26.0, add_rect.center().y - galley.size().y * 0.5),
                    galley,
                    p.text,
                );
                if add_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    let mut r = blank_rule();
                    r.action = Action::Respond {
                        status: 200,
                        headers: "Content-Type: application/json".into(),
                        body: "{\n  \"mocked\": true\n}".into(),
                    };
                    app.mock.insert_new(r);
                }
                ui.add_space(4.0);
                ui.menu_button(RichText::new("Start from a template…").size(13.5), |ui| {
                    ui.set_min_width(260.0);
                    for (label, rule) in templates() {
                        if ui.button(label).clicked() {
                            app.mock.insert_new(rule);
                            ui.close();
                        }
                    }
                });
            });

            ui.add_space(10.0);

            // ---------------------------------------------------------------- rules
            let q = app.mock.search.trim().to_ascii_lowercase();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let n = app.mock.rules.len();
                if n == 0 {
                    empty_state(ui, p);
                }
                let list_w = ui.available_width();
                let mut shown = 0;
                for i in 0..n {
                    if !q.is_empty() {
                        let r = &app.mock.rules[i];
                        let hay = format!(
                            "{} {} {} {}",
                            r.display_name(),
                            r.pattern,
                            action_summary(&r.action),
                            r.method
                        )
                        .to_ascii_lowercase();
                        if !q.split_whitespace().all(|w| hay.contains(w)) {
                            continue;
                        }
                    }
                    shown += 1;
                    let id = app.mock.rules[i].id;
                    let ctx = RowCtx {
                        index: i,
                        count: n,
                        expanded: app.mock.expanded.contains(&id),
                        hit: hits.get(&id).copied(),
                        tested: matches!(test_hit, Some(Ok(t)) if t == i),
                    };
                    rule_card(ui, p, &mut app.mock.rules[i], &ctx, list_w, &mut op);
                    ui.add_space(8.0);
                }
                if n > 0 && shown == 0 {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(format!("No rules match \"{}\"", app.mock.search.trim())).color(p.dim));
                    });
                    ui.add_space(20.0);
                }

                // Default fall-through row
                let avail = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, 38.0), Sense::hover());
                ui.painter().rect(
                    rect,
                    CornerRadius::same(4),
                    Color32::TRANSPARENT,
                    Stroke::new(1.0_f32, p.border),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    Pos2::new(rect.min.x + 16.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    "Everything else",
                    FontId::proportional(13.5),
                    p.dim,
                );
                draw_icon(
                    ui.painter(),
                    Rect::from_center_size(Pos2::new(rect.min.x + 130.0, rect.center().y), Vec2::splat(14.0)),
                    Icon::ArrowRight,
                    p.dim,
                    1.5,
                );
                ui.painter().text(
                    Pos2::new(rect.min.x + 148.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    "Pass it through to the real server, untouched",
                    FontId::proportional(13.5),
                    p.dim,
                );

                if n > 0 {
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if !app.mock.confirm_clear {
                            if ui
                                .add(egui::Button::new(RichText::new("Remove all rules…").color(p.dim)).frame(false))
                                .clicked()
                            {
                                app.mock.confirm_clear = true;
                            }
                        } else {
                            ui.label(RichText::new(format!("Remove all {n} rules?")).color(p.bad));
                            if ui.button(RichText::new("Yes, remove").color(p.bad)).clicked() {
                                app.mock.rules.clear();
                                app.mock.expanded.clear();
                                app.mock.confirm_clear = false;
                                app.toast("All rules removed — Revert brings them back until you save");
                            }
                            if ui.button("Cancel").clicked() {
                                app.mock.confirm_clear = false;
                            }
                        }
                    });
                }
            });
        });

    if let Some(op) = op {
        match op {
            Op::Up(i) if i > 0 => app.mock.rules.swap(i, i - 1),
            Op::Down(i) if i + 1 < app.mock.rules.len() => app.mock.rules.swap(i, i + 1),
            Op::Remove(i) => {
                let r = app.mock.rules.remove(i);
                app.mock.expanded.remove(&r.id);
                app.toast(format!("Removed \"{}\" — Revert to undo", r.display_name()));
            }
            Op::Duplicate(i) => {
                let mut r = app.mock.rules[i].clone();
                r.id = app.mock.take_id();
                if !r.title.trim().is_empty() {
                    r.title = format!("{} (copy)", r.title.trim());
                }
                app.mock.expanded.insert(r.id);
                app.mock.rules.insert(i + 1, r);
            }
            Op::Toggle(i) => app.mock.rules[i].enabled = !app.mock.rules[i].enabled,
            Op::ToggleExpand(id) => {
                if !app.mock.expanded.remove(&id) {
                    app.mock.expanded.insert(id);
                }
            }
            Op::Browse(id) => {
                let slot = app.mock.file_slot.clone();
                let sh = app.sh.clone();
                std::thread::spawn(move || {
                    let res = pick_file("Pick the file to reply with", "All files (*.*)|*.*");
                    *slot.lock().unwrap() = Some((id, res));
                    sh.repaint();
                });
            }
            _ => {}
        }
    }
}

fn draw_search_icon(ui: &mut egui::Ui, p: &Pal) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    draw_icon(ui.painter(), r, Icon::Search, p.dim, 1.5);
}

fn empty_state(ui: &mut egui::Ui, p: &Pal) {
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
        draw_icon(ui.painter(), r, Icon::Pencil, p.dim, 2.0);
        ui.add_space(8.0);
        ui.label(RichText::new("No rules yet").size(17.0).strong().color(p.text));
        ui.label(
            RichText::new("Add a rule above, pick a template, or drop an .htkrules file here.\nYou can also right-click a request on the View page to make a rule from it.")
                .color(p.dim),
        );
    });
    ui.add_space(24.0);
}

struct RowCtx {
    index: usize,
    count: usize,
    expanded: bool,
    hit: Option<(u64, u64)>,
    tested: bool,
}

fn rule_card(ui: &mut egui::Ui, p: &Pal, r: &mut Rule, c: &RowCtx, list_w: f32, op: &mut Option<Op>) {
    let problems = rule_problems(r);
    let stripe = if !r.enabled {
        p.border_strong
    } else if !problems.is_empty() {
        p.bad
    } else {
        action_color(p, &r.action)
    };
    let border = if c.tested {
        p.ok
    } else if c.expanded {
        p.border_strong
    } else {
        p.border
    };
    let card_inner_w = (list_w - 28.0).max(200.0);
    let resp = Frame::new()
        .fill(if r.enabled { p.card } else { p.card_alt })
        .stroke(Stroke::new(if c.tested { 1.5_f32 } else { 1.0_f32 }, border))
        .corner_radius(4)
        .inner_margin(Margin { left: 16, right: 10, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_width(card_inner_w);
            ui.set_max_width(card_inner_w);
            ui.push_id(r.id, |ui| {
                header_row(ui, p, r, c, &problems, op);
                if c.expanded {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    editor(ui, p, r, &problems, op);
                }
            });
        })
        .response;
    let rr = resp.rect;
    ui.painter().rect_filled(
        Rect::from_min_size(rr.min, Vec2::new(4.0, rr.height())),
        CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 },
        stripe,
    );
}

fn header_row(ui: &mut egui::Ui, p: &Pal, r: &mut Rule, c: &RowCtx, problems: &[String], op: &mut Option<Op>) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.label(RichText::new(format!("#{}", c.index + 1)).monospace().size(12.0).color(p.dim));
        if switch(ui, p, r.enabled) {
            *op = Some(Op::Toggle(c.index));
        }
        ui.add_space(4.0);

        let text_col = if r.enabled { p.text } else { p.dim };
        let right_w = 210.0;
        let left_w = (ui.available_width() - right_w).max(160.0);
        let summary = ui
            .allocate_ui_with_layout(Vec2::new(left_w, 26.0), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if r.websocket {
                    chip(ui, "WS", p.info);
                } else {
                    let m = if r.method == "ANY" { "ANY" } else { r.method.as_str() };
                    chip(ui, m, method_color(p, m));
                }
                let title = r.title.trim();
                if !title.is_empty() {
                    ui.add(egui::Label::new(RichText::new(title).size(14.0).strong().color(text_col)).truncate());
                    ui.label(RichText::new("·").color(p.dim));
                }
                ui.add(
                    egui::Label::new(RichText::new(match_summary(r)).monospace().size(12.5).color(text_col))
                        .truncate(),
                );
                if !r.conditions.is_empty() {
                    chip(ui, &format!("+{} if", r.conditions.len()), p.dim).on_hover_text(
                        r.conditions.iter().map(|c| c.summary()).collect::<Vec<_>>().join("\n"),
                    );
                }
                let (ar, _) = ui.allocate_exact_size(Vec2::new(16.0, 14.0), Sense::hover());
                draw_icon(ui.painter(), ar, Icon::ArrowRight, p.dim, 1.5);
                chip(ui, &action_summary(&r.action), if r.enabled { action_color(p, &r.action) } else { p.dim });
                if !problems.is_empty() {
                    chip(ui, "! check", p.bad).on_hover_text(problems.join("\n"));
                }
            })
            .response
            .interact(Sense::click());
        if summary.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            *op = Some(Op::ToggleExpand(r.id));
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let sz = Vec2::splat(26.0);
            let ic = p.blue_hover;
            if icon_button(ui, sz, if c.expanded { Icon::ChevronUp } else { Icon::ChevronDown }, ic, p.card_hover, Color32::TRANSPARENT, if c.expanded { "Collapse" } else { "Edit" }).clicked() {
                *op = Some(Op::ToggleExpand(r.id));
            }
            if icon_button(ui, sz, Icon::Trash, p.bad, p.card_hover, Color32::TRANSPARENT, "Delete rule").clicked() {
                *op = Some(Op::Remove(c.index));
            }
            if icon_button(ui, sz, Icon::Copy, ic, p.card_hover, Color32::TRANSPARENT, "Duplicate rule").clicked() {
                *op = Some(Op::Duplicate(c.index));
            }
            let down_ok = c.index + 1 < c.count;
            if icon_button(ui, sz, Icon::ArrowDown, if down_ok { ic } else { p.border_strong }, p.card_hover, Color32::TRANSPARENT, "Move down (lower priority)").clicked() && down_ok {
                *op = Some(Op::Down(c.index));
            }
            let up_ok = c.index > 0;
            if icon_button(ui, sz, Icon::ArrowUp, if up_ok { ic } else { p.border_strong }, p.card_hover, Color32::TRANSPARENT, "Move up (higher priority)").clicked() && up_ok {
                *op = Some(Op::Up(c.index));
            }
            ui.add_space(6.0);
            match c.hit {
                Some((n, at)) => {
                    ui.label(RichText::new(format!("{n} hit{} · {}", if n == 1 { "" } else { "s" }, ago(at))).size(11.5).color(p.ok))
                        .on_hover_text("Requests this rule handled since ReqScope started");
                }
                None => {
                    ui.label(RichText::new("no hits").size(11.5).color(p.dim));
                }
            }
        });
    });
}

fn panel<R>(ui: &mut egui::Ui, p: &Pal, title: &str, color: Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // Inner width = outer width minus 2×12 margin and the 1px stroke on each side, so the
    // panel never pushes its column (and with it the whole card) wider.
    let inner_w = (ui.available_width() - 26.0).max(120.0);
    Frame::new()
        .fill(p.card_alt)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(4)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.label(RichText::new(title).size(11.5).strong().color(color));
            ui.add_space(6.0);
            add(ui)
        })
        .inner
}

fn field_label(ui: &mut egui::Ui, p: &Pal, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(p.dim));
}

fn editor(ui: &mut egui::Ui, p: &Pal, r: &mut Rule, problems: &[String], op: &mut Option<Op>) {
    ui.horizontal(|ui| {
        field_label(ui, p, "Name");
        ui.add(
            egui::TextEdit::singleline(&mut r.title)
                .hint_text(RichText::new("Optional — shown instead of the matcher").color(p.dim))
                .desired_width((ui.available_width() - 4.0).min(520.0)),
        );
    });
    if !problems.is_empty() {
        ui.add_space(4.0);
        for pr in problems {
            ui.label(RichText::new(format!("⚠ {pr}")).size(12.0).color(p.bad));
        }
    }
    ui.add_space(8.0);
    let wide = ui.available_width() > 880.0;
    if wide {
        ui.columns(2, |cols| {
            when_panel(&mut cols[0], p, r);
            then_panel(&mut cols[1], p, r, op);
        });
    } else {
        when_panel(ui, p, r);
        ui.add_space(8.0);
        then_panel(ui, p, r, op);
    }
}

fn when_panel(ui: &mut egui::Ui, p: &Pal, r: &mut Rule) {
    panel(ui, p, "WHEN", p.accent, |ui| {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut r.websocket, false, "HTTP request");
            ui.selectable_value(&mut r.websocket, true, "WebSocket");
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if !r.websocket {
                egui::ComboBox::from_id_salt("method")
                    .width(92.0)
                    .selected_text(if r.method == "ANY" { "Any method" } else { r.method.as_str() })
                    .show_ui(ui, |ui| {
                        for m in METHODS {
                            ui.selectable_value(&mut r.method, m.to_string(), if m == "ANY" { "Any method" } else { m });
                        }
                    });
            }
            egui::ComboBox::from_id_salt("kind")
                .width(140.0)
                .selected_text(r.kind.label())
                .show_ui(ui, |ui| {
                    for k in MatchKind::ALL {
                        ui.selectable_value(&mut r.kind, k, k.label());
                    }
                });
        });
        if r.kind != MatchKind::Anything {
            let hint = match r.kind {
                MatchKind::HostIs => "api.example.com",
                MatchKind::UrlRegex => r"^https://.*\.example\.com/api/",
                MatchKind::PathStarts => "/api/",
                MatchKind::UrlExact => "https://example.com/page",
                _ => "example.com/api",
            };
            ui.add(
                egui::TextEdit::singleline(&mut r.pattern)
                    .hint_text(RichText::new(hint).color(p.dim))
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY),
            );
        }

        // Extra conditions
        let mut remove = None;
        for (ci, cond) in r.conditions.iter_mut().enumerate() {
            ui.add_space(6.0);
            ui.push_id(("cond", ci), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("and").italics().color(p.dim));
                    egui::ComboBox::from_id_salt("ckind")
                        .width(170.0)
                        .selected_text(cond.label())
                        .show_ui(ui, |ui| {
                            for d in Condition::all_defaults() {
                                let same = cond.same_kind(&d);
                                if ui.selectable_label(same, d.label()).clicked() && !same {
                                    *cond = d;
                                }
                            }
                        });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, Vec2::splat(22.0), Icon::CloseX, p.dim, p.card_hover, Color32::TRANSPARENT, "Remove condition").clicked() {
                            remove = Some(ci);
                        }
                    });
                });
                condition_fields(ui, p, cond);
                if let Some(e) = cond.problem() {
                    ui.label(RichText::new(e).size(11.5).color(p.bad));
                }
            });
        }
        if let Some(ci) = remove {
            r.conditions.remove(ci);
        }
        ui.add_space(6.0);
        ui.menu_button(RichText::new("+ Add condition").color(p.blue_hover), |ui| {
            for d in Condition::all_defaults() {
                if ui.button(d.label()).clicked() {
                    r.conditions.push(d);
                    ui.close();
                }
            }
        });
    });
}

fn condition_fields(ui: &mut egui::Ui, p: &Pal, c: &mut Condition) {
    let mono = egui::TextStyle::Monospace;
    match c {
        Condition::Header { name, value } => {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(name).hint_text(RichText::new("Header name").color(p.dim)).desired_width(140.0));
                ui.label(RichText::new("contains").color(p.dim));
                ui.add(egui::TextEdit::singleline(value).hint_text(RichText::new("(any value)").color(p.dim)).font(mono).desired_width(f32::INFINITY));
            });
        }
        Condition::Query { name, value } => {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(name).hint_text(RichText::new("param").color(p.dim)).font(mono.clone()).desired_width(120.0));
                ui.label(RichText::new("=").color(p.dim));
                ui.add(egui::TextEdit::singleline(value).hint_text(RichText::new("(any value)").color(p.dim)).font(mono).desired_width(f32::INFINITY));
            });
        }
        Condition::BodyContains { text } => {
            ui.add(egui::TextEdit::singleline(text).hint_text(RichText::new("text in the request body").color(p.dim)).font(mono).desired_width(f32::INFINITY));
        }
        Condition::BodyRegex { pattern } => {
            ui.add(egui::TextEdit::singleline(pattern).hint_text(RichText::new(r#""userId":\s*\d+"#).color(p.dim)).font(mono).desired_width(f32::INFINITY));
        }
        Condition::JsonBody { json } => {
            ui.add(egui::TextEdit::multiline(json).code_editor().desired_rows(3).desired_width(f32::INFINITY));
            ui.label(RichText::new("Matches when the request JSON contains these fields and values.").size(11.5).color(p.dim));
        }
        Condition::Protocol { https } => {
            ui.horizontal(|ui| {
                ui.selectable_value(https, true, "HTTPS");
                ui.selectable_value(https, false, "plain HTTP");
            });
        }
        Condition::Port { port } => {
            ui.add(egui::DragValue::new(port).range(1..=65535));
        }
    }
}

fn then_panel(ui: &mut egui::Ui, p: &Pal, r: &mut Rule, op: &mut Option<Op>) {
    let rule_id = r.id;
    panel(ui, p, "THEN", p.info, |ui| {
        egui::ComboBox::from_id_salt("action")
            .width(ui.available_width().min(360.0))
            .selected_text(r.action.label())
            .show_ui(ui, |ui| {
                for a in Action::all_defaults() {
                    let same = r.action.same_kind(&a);
                    if ui.selectable_label(same, a.label()).clicked() && !same {
                        r.action = a;
                    }
                }
            });
        ui.add_space(6.0);
        action_fields(ui, p, &mut r.action, rule_id, op);
    });
}

fn json_tidy_button(ui: &mut egui::Ui, text: &mut String) {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim()) {
        if ui.small_button("Format JSON").clicked() {
            if let Ok(s) = serde_json::to_string_pretty(&v) {
                *text = s;
            }
        }
    }
}

fn status_row(ui: &mut egui::Ui, p: &Pal, label: &str, status: &mut u16, allow_zero: bool) {
    ui.horizontal(|ui| {
        field_label(ui, p, label);
        ui.add(egui::DragValue::new(status).range(if allow_zero { 0..=599 } else { 100..=599 }));
        if *status >= 100 {
            ui.label(RichText::new(reason_phrase(*status)).color(p.dim));
        } else {
            ui.label(RichText::new("keep the real status").color(p.dim));
        }
    });
}

fn find_replace(ui: &mut egui::Ui, p: &Pal, find: &mut String, replace: &mut String, regex: &mut bool) {
    ui.horizontal(|ui| {
        field_label(ui, p, "Find");
        ui.add(egui::TextEdit::singleline(find).hint_text(RichText::new("text or regex").color(p.dim)).font(egui::TextStyle::Monospace).desired_width((ui.available_width() - 84.0).max(80.0)));
        ui.checkbox(regex, "regex");
    });
    ui.horizontal(|ui| {
        field_label(ui, p, "Replace");
        ui.add(egui::TextEdit::singleline(replace).hint_text(RichText::new(if *regex { "use $1 for groups" } else { "replacement" }).color(p.dim)).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
    });
}

fn action_fields(ui: &mut egui::Ui, p: &Pal, a: &mut Action, rule_id: u64, op: &mut Option<Op>) {
    match a {
        Action::Respond { status, headers, body } => {
            status_row(ui, p, "Status", status, false);
            ui.add_space(4.0);
            field_label(ui, p, "Headers — one per line, Name: value");
            ui.add(egui::TextEdit::multiline(headers).code_editor().desired_rows(2).desired_width(f32::INFINITY));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                field_label(ui, p, "Body");
                json_tidy_button(ui, body);
            });
            ui.add(egui::TextEdit::multiline(body).code_editor().desired_rows(6).desired_width(f32::INFINITY));
        }
        Action::RespondFile { status, headers, path } => {
            status_row(ui, p, "Status", status, false);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                field_label(ui, p, "File");
                ui.add(egui::TextEdit::singleline(path).hint_text(RichText::new(r"C:\mock\data.json").color(p.dim)).font(egui::TextStyle::Monospace).desired_width((ui.available_width() - 96.0).max(120.0)));
                if ui.button("Browse…").clicked() {
                    *op = Some(Op::Browse(rule_id));
                }
            });
            ui.label(RichText::new("Read fresh on every request, so you can edit the file while testing. Content-Type is guessed from the extension unless set below.").size(11.5).color(p.dim));
            ui.add_space(4.0);
            field_label(ui, p, "Extra headers (optional)");
            ui.add(egui::TextEdit::multiline(headers).code_editor().desired_rows(2).desired_width(f32::INFINITY));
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
            ui.label(RichText::new("Anything left empty is left alone.").size(11.5).color(p.dim));
            ui.add_space(4.0);
            egui::CollapsingHeader::new(RichText::new("Request — before it's sent").strong())
                .id_salt("treq")
                .default_open(!req_headers.is_empty() || !req_find.is_empty() || !req_json_patch.trim().is_empty())
                .show(ui, |ui| {
                    field_label(ui, p, "Headers — Name: value sets, -Name removes");
                    ui.add(egui::TextEdit::multiline(req_headers).code_editor().hint_text(RichText::new("Authorization: Bearer test\n-Cookie").color(p.dim)).desired_rows(2).desired_width(f32::INFINITY));
                    ui.add_space(4.0);
                    find_replace(ui, p, req_find, req_replace, req_regex);
                    ui.add_space(4.0);
                    field_label(ui, p, "JSON body patch (RFC 6902)");
                    ui.add(egui::TextEdit::multiline(req_json_patch).code_editor().hint_text(RichText::new(r#"[{"op":"replace","path":"/field","value":false}]"#).color(p.dim)).desired_rows(3).desired_width(f32::INFINITY));
                });
            egui::CollapsingHeader::new(RichText::new("Response — before it's returned").strong())
                .id_salt("tresp")
                .default_open(true)
                .show(ui, |ui| {
                    status_row(ui, p, "Status", resp_status, true);
                    field_label(ui, p, "Headers — Name: value sets, -Name removes");
                    ui.add(egui::TextEdit::multiline(resp_headers).code_editor().hint_text(RichText::new("Access-Control-Allow-Origin: *\n-Content-Security-Policy").color(p.dim)).desired_rows(2).desired_width(f32::INFINITY));
                    ui.add_space(4.0);
                    find_replace(ui, p, resp_find, resp_replace, resp_regex);
                    ui.add_space(4.0);
                    field_label(ui, p, "JSON body patch (RFC 6902)");
                    ui.add(egui::TextEdit::multiline(resp_json_patch).code_editor().hint_text(RichText::new(r#"[{"op":"replace","path":"/status","value":"ok"}]"#).color(p.dim)).desired_rows(3).desired_width(f32::INFINITY));
                });
        }
        Action::Forward { target } => {
            ui.horizontal(|ui| {
                field_label(ui, p, "Send to");
                ui.add(egui::TextEdit::singleline(target).hint_text(RichText::new("https://staging.example.com").color(p.dim)).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
            });
            ui.label(RichText::new("Scheme, host and port change; the path and query stay the same.").size(11.5).color(p.dim));
        }
        Action::Delay { ms } => {
            ui.horizontal(|ui| {
                field_label(ui, p, "Wait");
                ui.add(egui::DragValue::new(ms).range(0..=600_000).speed(50).suffix(" ms"));
                for preset in [500u64, 1000, 3000, 10_000] {
                    if ui.small_button(format!("{} s", preset as f32 / 1000.0)).clicked() {
                        *ms = preset;
                    }
                }
            });
            ui.label(RichText::new("Then the request goes on to the real server as normal.").size(11.5).color(p.dim));
        }
        Action::PauseRequest | Action::PauseResponse | Action::PauseBoth => {
            ui.label(RichText::new("Matching traffic stops on the View page. Edit it there, then resume, reply yourself, or close it.").color(p.dim));
        }
        Action::Close => {
            ui.label(RichText::new("The connection is closed straight away, with no reply.").color(p.dim));
        }
        Action::Timeout => {
            ui.label(RichText::new("The connection is held open with no reply (up to 5 minutes).").color(p.dim));
        }
        Action::Passthrough => {
            ui.label(RichText::new("Sent to the real server unchanged. Useful above broader rules to carve out exceptions.").color(p.dim));
        }
    }
}

//! "Send" page: multi-tab HTTP request composer with blue Send arrow, collapsible
//! REQUEST HEADERS / REQUEST BODY panels, and side-by-side response viewer.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use egui::{
    Align, Color32, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};

use super::{
    body_box, card, chip, draw_icon, empty_state_icon, headers_grid, icon_button, section_title,
    Icon, Pal, SIDEBAR_WIDTH,
};
use crate::model::*;
use crate::App;

type Outcome = (Result<Resp, String>, f64);

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyFormat {
    Text,
    Json,
    Form,
    Xml,
}

impl BodyFormat {
    fn label(self) -> &'static str {
        match self {
            BodyFormat::Text => "Text",
            BodyFormat::Json => "JSON",
            BodyFormat::Form => "Form",
            BodyFormat::Xml => "XML",
        }
    }
    fn content_type(self) -> &'static str {
        match self {
            BodyFormat::Text => "text/plain",
            BodyFormat::Json => "application/json",
            BodyFormat::Form => "application/x-www-form-urlencoded",
            BodyFormat::Xml => "application/xml",
        }
    }
}

pub struct SendTab {
    pub id: u64,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    body_format: BodyFormat,
    headers_open: bool,
    body_open: bool,
    inflight: Option<Instant>,
    slot: Arc<Mutex<Option<Outcome>>>,
    last: Option<Outcome>,
    mode: BodyMode,
    view: Option<BodyView>,
}

impl SendTab {
    fn blank(id: u64) -> Self {
        SendTab {
            id,
            method: "GET".into(),
            url: String::new(),
            headers: vec![
                ("user-agent".into(), "ReqScope/0.1".into()),
                ("accept".into(), "*/*".into()),
                (String::new(), String::new()),
            ],
            body: String::new(),
            body_format: BodyFormat::Text,
            headers_open: true,
            body_open: false,
            inflight: None,
            slot: Arc::new(Mutex::new(None)),
            last: None,
            mode: BodyMode::Auto,
            view: None,
        }
    }

    fn from_req(id: u64, r: &Req) -> Self {
        let mut headers: Vec<(String, String)> = r
            .headers
            .iter()
            .filter(|(k, _)| {
                !matches!(
                    k.to_ascii_lowercase().as_str(),
                    "content-length" | "proxy-connection" | "connection"
                )
            })
            .cloned()
            .collect();
        let decoded = decode_body(&r.headers, &r.body).unwrap_or_else(|_| r.body.clone());
        if decoded != r.body {
            headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-encoding"));
        }
        headers.push((String::new(), String::new()));
        let body = String::from_utf8_lossy(&decoded).into_owned();
        let body_format = match header(&r.headers, "content-type")
            .unwrap_or("")
            .to_ascii_lowercase()
        {
            ct if ct.contains("json") => BodyFormat::Json,
            ct if ct.contains("x-www-form-urlencoded") => BodyFormat::Form,
            ct if ct.contains("xml") => BodyFormat::Xml,
            _ => BodyFormat::Text,
        };
        let has_body = !body.is_empty();
        SendTab {
            id,
            method: r.method.clone(),
            url: r.url(),
            headers,
            body,
            body_format,
            headers_open: true,
            body_open: has_body,
            inflight: None,
            slot: Arc::new(Mutex::new(None)),
            last: None,
            mode: BodyMode::Auto,
            view: None,
        }
    }

    fn title(&self) -> String {
        let u = self.url.trim();
        if u.is_empty() {
            return "New request".into();
        }
        let stripped = u
            .strip_prefix("https://")
            .or_else(|| u.strip_prefix("http://"))
            .unwrap_or(u);
        if stripped.len() > 24 {
            format!("{}...", &stripped[..21])
        } else {
            stripped.to_string()
        }
    }

    fn ensure_trailing_blank_header(&mut self) {
        let needs = self
            .headers
            .last()
            .map(|(k, v)| !k.is_empty() || !v.is_empty())
            .unwrap_or(true);
        if needs {
            self.headers.push((String::new(), String::new()));
        }
    }

    fn build_req(&self) -> Result<Req, String> {
        let Some((scheme, host, port, path)) = parse_url(&self.url) else {
            return Err("Enter a valid URL starting with http:// or https://".into());
        };
        let headers: Headers = self
            .headers
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        Ok(Req {
            method: self.method.clone(),
            scheme,
            host,
            port,
            path,
            headers,
            body: self.body.clone().into_bytes(),
        })
    }
}

pub struct SendState {
    pub tabs: Vec<SendTab>,
    pub active: usize,
    next_id: u64,
}

impl Default for SendState {
    fn default() -> Self {
        SendState {
            tabs: vec![SendTab::blank(1)],
            active: 0,
            next_id: 2,
        }
    }
}

impl SendState {
    pub fn open_from_req(&mut self, r: &Req) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(SendTab::from_req(id, r));
        self.active = self.tabs.len() - 1;
    }

    fn add_blank(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(SendTab::blank(id));
        self.active = self.tabs.len() - 1;
    }
}

pub fn show(app: &mut App, ctx: &egui::Context, p: &Pal) {
    // Poll completed async responses across all tabs
    for tab in &mut app.send.tabs {
        if let Some(done) = tab.slot.lock().unwrap().take() {
            tab.inflight = None;
            tab.view = done
                .0
                .as_ref()
                .ok()
                .filter(|r| !r.body.is_empty())
                .map(|r| render_body(&r.headers, &r.body, tab.mode));
            tab.last = Some(done);
        }
    }
    if app.send.tabs.is_empty() {
        app.send.add_blank();
    }
    if app.send.active >= app.send.tabs.len() {
        app.send.active = app.send.tabs.len() - 1;
    }

    // Top tab strip
    egui::TopBottomPanel::top("send-tabs")
        .exact_height(36.0)
        .show_separator_line(false)
        .frame(Frame::new().fill(p.bg))
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let mut select = None;
                let mut close = None;
                let count = app.send.tabs.len();
                for (i, tab) in app.send.tabs.iter().enumerate() {
                    let active = i == app.send.active;
                    let tab_bg = if active { p.card } else { p.card_alt };
                    let tab_w = 186.0;
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(tab_w, 36.0), Sense::click());
                    ui.painter().rect_filled(rect, 0, tab_bg);
                    if active {
                        ui.painter().rect_filled(
                            Rect::from_min_size(rect.min, Vec2::new(rect.width(), 2.5)),
                            0,
                            p.accent,
                        );
                    }
                    let m_col = p.method(&tab.method);
                    ui.painter().text(
                        Pos2::new(rect.min.x + 12.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &tab.method,
                        egui::FontId::monospace(11.5),
                        m_col,
                    );
                    let title = tab.title();
                    let title_col = if active { p.text } else { p.dim };
                    let title_x = rect.min.x + 16.0 + (tab.method.len() as f32 * 7.2).max(28.0);
                    let clip = ui.painter().with_clip_rect(Rect::from_min_max(
                        Pos2::new(title_x, rect.min.y),
                        Pos2::new(rect.max.x - 26.0, rect.max.y),
                    ));
                    clip.text(
                        Pos2::new(title_x, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        title,
                        egui::FontId::proportional(13.0),
                        title_col,
                    );

                    // Close icon on active or hovered tab (when >1 tab)
                    let mut closed_here = false;
                    if count > 1 && (active || resp.hovered()) {
                        let x_rect = Rect::from_center_size(
                            Pos2::new(rect.max.x - 14.0, rect.center().y),
                            Vec2::splat(16.0),
                        );
                        let x_resp = ui.interact(
                            x_rect,
                            egui::Id::new(("send-tab-close", tab.id)),
                            Sense::click(),
                        );
                        draw_icon(
                            ui.painter(),
                            x_rect.shrink(3.0),
                            Icon::CloseX,
                            if x_resp.hovered() { p.text } else { p.dim },
                            1.5,
                        );
                        if x_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            close = Some(i);
                            closed_here = true;
                        }
                    }
                    if !closed_here
                        && resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        select = Some(i);
                    }
                }

                if icon_button(
                    ui,
                    Vec2::splat(30.0),
                    Icon::Plus,
                    p.text,
                    p.card_hover,
                    Color32::TRANSPARENT,
                    "New request tab",
                )
                .clicked()
                {
                    app.send.add_blank();
                }

                if let Some(i) = select {
                    app.send.active = i;
                }
                if let Some(i) = close {
                    app.send.tabs.remove(i);
                    if app.send.active >= app.send.tabs.len() {
                        app.send.active = app.send.tabs.len().saturating_sub(1);
                    }
                }
            });
        });

    let total_w = (ctx.content_rect().width() - SIDEBAR_WIDTH).max(400.0);

    // Right pane: Response viewer
    egui::SidePanel::right("send-response")
        .resizable(true)
        .default_width(total_w * 0.48)
        .min_width(300.0)
        .max_width(total_w * 0.70)
        .frame(Frame::new().fill(p.bg).inner_margin(Margin::same(16)))
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("send-resp-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| response_side(app, ui, p));
        });

    // Left pane: URL bar + Collapsible REQUEST HEADERS + REQUEST BODY
    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.bg))
        .show(ctx, |ui| {
            let mut send_now = false;
            let mut copy_curl = false;

            // Top URL bar strip
            let bar_h = 40.0;
            Frame::new()
                .fill(p.input_bg)
                .stroke(Stroke::new(1.0_f32, p.border))
                .show(ui, |ui| {
                    ui.set_height(bar_h);
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let tab = &mut app.send.tabs[app.send.active];

                        // Colored left stripe matching method
                        let (stripe_r, _) =
                            ui.allocate_exact_size(Vec2::new(4.0, bar_h), Sense::hover());
                        ui.painter()
                            .rect_filled(stripe_r, 0, p.method(&tab.method));

                        ui.add_space(6.0);
                        egui::ComboBox::from_id_salt(("send-method", tab.id))
                            .width(76.0)
                            .selected_text(
                                RichText::new(&tab.method)
                                    .strong()
                                    .color(p.text),
                            )
                            .show_ui(ui, |ui| {
                                for m in &METHODS[1..8] {
                                    ui.selectable_value(&mut tab.method, m.to_string(), *m);
                                }
                            });

                        ui.add_space(6.0);
                        let url_w = (ui.available_width() - 94.0).max(120.0);
                        let url_resp = ui.add(
                            egui::TextEdit::singleline(&mut tab.url)
                                .frame(false)
                                .hint_text(
                                    RichText::new("https://api.example.com/v1/resource")
                                        .color(p.dim),
                                )
                                .font(egui::TextStyle::Monospace)
                                .desired_width(url_w),
                        );
                        if url_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            send_now = true;
                        }

                        // Copy as cURL button
                        if icon_button(
                            ui,
                            Vec2::new(38.0, bar_h),
                            Icon::Copy,
                            p.text,
                            p.card_hover,
                            p.card_alt,
                            "Copy request as cURL",
                        )
                        .clicked()
                        {
                            copy_curl = true;
                        }

                        // Vivid blue Send button with white right arrow
                        let busy = tab.inflight.is_some();
                        let (srect, sresp) =
                            ui.allocate_exact_size(Vec2::new(48.0, bar_h), Sense::click());
                        let fill = if busy {
                            p.border_strong
                        } else if sresp.hovered() {
                            p.blue_hover
                        } else {
                            p.blue
                        };
                        ui.painter().rect_filled(srect, 0, fill);
                        if busy {
                            ui.put(srect, egui::Spinner::new().size(16.0).color(Color32::WHITE));
                        } else {
                            draw_icon(
                                ui.painter(),
                                srect.shrink(11.0),
                                Icon::ArrowRight,
                                Color32::WHITE,
                                2.0,
                            );
                        }
                        if !busy
                            && sresp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Send request")
                                .clicked()
                        {
                            send_now = true;
                        }
                    });
                });

            if copy_curl {
                match app.send.tabs[app.send.active].build_req() {
                    Ok(req) => {
                        ctx.copy_text(to_curl(&req));
                        app.toast("cURL command copied");
                    }
                    Err(e) => app.toast(e),
                }
            }
            if send_now {
                start_send(app);
            }

            // Request body pinned collapsible footer / request headers scrollable above
            let body_open = app.send.tabs[app.send.active].body_open;
            let body_panel_h = if body_open { 240.0 } else { 42.0 };

            egui::TopBottomPanel::bottom("send-req-body-panel")
                .exact_height(body_panel_h)
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(p.card_alt)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .inner_margin(Margin::symmetric(14, 8)),
                )
                .show_inside(ui, |ui| {
                    let tab = &mut app.send.tabs[app.send.active];
                    ui.horizontal(|ui| {
                        let chev = if tab.body_open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronUp
                        };
                        if icon_button(
                            ui,
                            Vec2::splat(22.0),
                            chev,
                            p.dim,
                            p.card_hover,
                            Color32::TRANSPARENT,
                            "Toggle request body",
                        )
                        .clicked()
                        {
                            tab.body_open = !tab.body_open;
                        }
                        if ui
                            .add(
                                egui::Label::new(
                                    RichText::new("REQUEST BODY")
                                        .size(14.5)
                                        .strong()
                                        .color(p.dim),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            tab.body_open = !tab.body_open;
                        }
                        ui.add_space(6.0);
                        egui::ComboBox::from_id_salt(("send-body-fmt", tab.id))
                            .width(78.0)
                            .selected_text(tab.body_format.label())
                            .show_ui(ui, |ui| {
                                for f in [
                                    BodyFormat::Text,
                                    BodyFormat::Json,
                                    BodyFormat::Form,
                                    BodyFormat::Xml,
                                ] {
                                    if ui
                                        .selectable_value(&mut tab.body_format, f, f.label())
                                        .clicked()
                                    {
                                        // Update Content-Type header if non-empty body
                                        if let Some(slot) = tab
                                            .headers
                                            .iter_mut()
                                            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                                        {
                                            slot.1 = f.content_type().to_string();
                                        } else {
                                            tab.headers.insert(
                                                0,
                                                ("content-type".into(), f.content_type().into()),
                                            );
                                        }
                                    }
                                }
                            });
                        chip(ui, &format!("{} bytes", tab.body.len()), p.dim);

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(
                                ui,
                                Vec2::splat(24.0),
                                Icon::Format,
                                p.dim,
                                p.card_hover,
                                Color32::TRANSPARENT,
                                "Pretty-format JSON body",
                            )
                            .clicked()
                            {
                                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&tab.body)
                                {
                                    if let Ok(pretty) = serde_json::to_string_pretty(&v) {
                                        tab.body = pretty;
                                    }
                                }
                            }
                        });
                    });

                    if tab.body_open {
                        ui.add_space(8.0);
                        egui::ScrollArea::vertical()
                            .id_salt(("send-body-edit", tab.id))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut tab.body)
                                        .code_editor()
                                        .hint_text("Request body...")
                                        .desired_rows(9)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                    }
                });

            // Scrollable REQUEST HEADERS section
            egui::CentralPanel::default()
                .frame(Frame::new().fill(p.bg).inner_margin(Margin::same(16)))
                .show_inside(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("send-headers-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let tab = &mut app.send.tabs[app.send.active];
                            tab.ensure_trailing_blank_header();

                            ui.horizontal(|ui| {
                                let chev = if tab.headers_open {
                                    Icon::ChevronUp
                                } else {
                                    Icon::ChevronDown
                                };
                                if icon_button(
                                    ui,
                                    Vec2::splat(22.0),
                                    chev,
                                    p.dim,
                                    p.card_hover,
                                    Color32::TRANSPARENT,
                                    "Toggle request headers",
                                )
                                .clicked()
                                {
                                    tab.headers_open = !tab.headers_open;
                                }
                                if ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new("REQUEST HEADERS")
                                                .size(14.5)
                                                .strong()
                                                .color(p.dim),
                                        )
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    tab.headers_open = !tab.headers_open;
                                }
                            });

                            if tab.headers_open {
                                ui.add_space(10.0);
                                let mut remove = None;
                                let last_idx = tab.headers.len().saturating_sub(1);
                                let total_row_w = ui.available_width();
                                let name_w = ((total_row_w - 42.0) * 0.30).clamp(110.0, 220.0);
                                let val_w = (total_row_w - name_w - 48.0).max(120.0);

                                for (i, (k, v)) in tab.headers.iter_mut().enumerate() {
                                    let is_blank_last = i == last_idx && k.is_empty() && v.is_empty();
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        Frame::new()
                                            .fill(p.input_bg)
                                            .stroke(Stroke::new(1.0_f32, p.border))
                                            .corner_radius(3)
                                            .inner_margin(Margin::symmetric(8, 5))
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(k)
                                                        .frame(false)
                                                        .hint_text(
                                                            RichText::new("Header name")
                                                                .color(p.dim),
                                                        )
                                                        .desired_width(name_w - 16.0),
                                                );
                                            });
                                        Frame::new()
                                            .fill(p.input_bg)
                                            .stroke(Stroke::new(1.0_f32, p.border))
                                            .corner_radius(3)
                                            .inner_margin(Margin::symmetric(8, 5))
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(v)
                                                        .frame(false)
                                                        .hint_text(
                                                            RichText::new("Header value")
                                                                .color(p.dim),
                                                        )
                                                        .desired_width(val_w - 16.0),
                                                );
                                            });
                                        if !is_blank_last {
                                            if icon_button(
                                                ui,
                                                Vec2::splat(28.0),
                                                Icon::Trash,
                                                Color32::WHITE,
                                                p.blue_hover,
                                                p.blue,
                                                "Remove header",
                                            )
                                            .clicked()
                                            {
                                                remove = Some(i);
                                            }
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
                                if let Some(i) = remove {
                                    tab.headers.remove(i);
                                }
                                tab.ensure_trailing_blank_header();
                            }
                        });
                });
        });
}

fn start_send(app: &mut App) {
    let tab = &mut app.send.tabs[app.send.active];
    let req = match tab.build_req() {
        Ok(r) => r,
        Err(e) => {
            tab.last = Some((Err(e), 0.0));
            tab.view = None;
            return;
        }
    };
    tab.inflight = Some(Instant::now());
    let slot = tab.slot.clone();
    let sh = app.sh.clone();
    app.rt.spawn(async move {
        let t = Instant::now();
        let r = crate::proxy::upstream(&sh, &req).await;
        *slot.lock().unwrap() = Some((r, t.elapsed().as_secs_f64() * 1000.0));
        sh.repaint();
    });
}

fn response_side(app: &mut App, ui: &mut egui::Ui, p: &Pal) {
    let tab = &mut app.send.tabs[app.send.active];
    if let Some(started) = tab.inflight {
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(format!(
                    "Sending request... {:.1}s",
                    started.elapsed().as_secs_f32()
                ));
            });
        });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
        return;
    }
    let Some((res, ms)) = &tab.last else {
        empty_state_icon(
            ui,
            p,
            Icon::SendPlane,
            "Enter a URL and click Send to see the response",
        );
        return;
    };
    match res {
        Err(e) => {
            card(ui, p, |ui| {
                ui.label(RichText::new("Request failed").strong().size(15.5).color(p.bad));
                ui.add_space(4.0);
                ui.add(egui::Label::new(e).wrap());
            });
        }
        Ok(r) => {
            let r_clone = r.clone();
            let ms = *ms;
            card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} {}", r_clone.status, r_clone.reason))
                            .strong()
                            .size(18.0)
                            .color(p.status(r_clone.status)),
                    );
                    chip(ui, &human_ms(ms), p.dim);
                    chip(ui, &human_size(r_clone.body.len()), p.dim);
                });
                ui.add_space(8.0);
                section_title(ui, p, "Response headers");
                headers_grid(ui, p, "send-resp-h", &r_clone.headers);
            });
            if let Some(v) = tab.view.clone() {
                ui.add_space(12.0);
                card(ui, p, |ui| {
                    ui.horizontal(|ui| {
                        section_title(ui, p, "Response body");
                        chip(ui, v.kind, p.info);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Copy").clicked() {
                                ui.ctx().copy_text(v.text.clone());
                            }
                            for (m, l) in [
                                (BodyMode::Hex, "Hex"),
                                (BodyMode::Text, "Text"),
                                (BodyMode::Auto, "Auto"),
                            ] {
                                if ui.selectable_label(tab.mode == m, l).clicked() && tab.mode != m
                                {
                                    tab.mode = m;
                                    tab.view = Some(render_body(&r_clone.headers, &r_clone.body, m));
                                }
                            }
                        });
                    });
                    ui.add_space(6.0);
                    body_box(ui, p, "send-body", &v);
                });
            }
        }
    }
}

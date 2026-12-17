//! "View" page: the live list of captured requests and the inspector.

use egui::{Align, Color32, Frame, Layout, Margin, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};

use super::{
    accent_button, body_box, bold_text, card, chip, empty_state_icon, headers_grid, icon_button,
    orange_button, section_title, Icon, Pal, SIDEBAR_WIDTH,
};
use crate::launch;
use crate::model::*;
use crate::{App, Page};

pub struct ViewState {
    pub selected: Option<u64>,
    pub filter: String,
    pub reverse: bool,
    pub req_mode: BodyMode,
    pub resp_mode: BodyMode,
    cache: Option<CacheEntry>,
    respond_draft: Option<(u64, EditResp)>,
    detail_reset: bool,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState {
            selected: None,
            filter: String::new(),
            reverse: false,
            req_mode: BodyMode::Auto,
            resp_mode: BodyMode::Auto,
            cache: None,
            respond_draft: None,
            detail_reset: false,
        }
    }
}

struct CacheEntry {
    id: u64,
    version: u64,
    modes: (BodyMode, BodyMode),
    req: Option<BodyView>,
    resp: Option<BodyView>,
}

enum Act {
    Delete(u64),
    Resend(Req),
    MockRule(Req),
    CopyText(String, &'static str),
    Decide(u64, Decision),
    StartRespond(u64),
    CancelRespond,
    SaveBody(u64, bool),
}

fn matches_filter(x: &Exchange, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let status = x
        .resp
        .as_ref()
        .map(|r| r.status.to_string())
        .unwrap_or_else(|| match &x.state {
            State::Failed(_) => "failed error".into(),
            State::Paused => "paused".into(),
            _ => "pending".into(),
        });
    let mut hay = format!(
        "{} {} {} {} {} {} {}",
        x.req.method,
        status,
        x.req.host,
        x.req.path,
        x.source,
        category(x).label(),
        if x.mocked_by.is_some() { "mocked" } else { "" }
    );
    for (k, v) in &x.req.headers {
        hay.push(' ');
        hay.push_str(k);
        hay.push(':');
        hay.push_str(v);
    }
    if let Some(r) = &x.resp {
        for (k, v) in &r.headers {
            hay.push(' ');
            hay.push_str(k);
            hay.push(':');
            hay.push_str(v);
        }
    }
    let hay = hay.to_ascii_lowercase();
    terms.iter().all(|t| {
        if let Some(neg) = t.strip_prefix('-') {
            neg.is_empty() || !hay.contains(neg)
        } else {
            hay.contains(t.as_str())
        }
    })
}

pub fn show(app: &mut App, ctx: &egui::Context, p: &Pal) {
    let mut acts: Vec<Act> = Vec::new();
    let total_w = (ctx.content_rect().width() - SIDEBAR_WIDTH).max(400.0);

    egui::SidePanel::right("detail")
        .resizable(true)
        .default_width(total_w * 0.48)
        .min_width(340.0)
        .max_width(total_w * 0.72)
        .frame(Frame::new().fill(p.bg).inner_margin(Margin::same(14)))
        .show(ctx, |ui| detail(app, ui, p, &mut acts));

    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.bg))
        .show(ctx, |ui| {
            egui::TopBottomPanel::bottom("filterbar")
                .frame(
                    Frame::new()
                        .fill(p.card)
                        .inner_margin(Margin::symmetric(10, 7))
                        .stroke(Stroke::new(
                            1.0_f32,
                            if p.dark {
                                Color32::from_rgba_unmultiplied(0, 0, 0, 75)
                            } else {
                                p.border
                            },
                        )),
                )
                .show_inside(ui, |ui| filter_bar(app, ui, p));
            egui::CentralPanel::default()
                .frame(Frame::new().fill(p.bg))
                .show_inside(ui, |ui| table(app, ui, p));
        });

    for a in acts {
        match a {
            Act::Delete(id) => {
                app.sh.decide(id, Decision::Close);
                app.sh.exchanges.lock().unwrap().retain(|x| x.id != id);
                app.view.selected = None;
            }
            Act::Resend(req) => {
                app.send.open_from_req(&req);
                app.page = Page::Send;
            }
            Act::MockRule(req) => {
                app.mock.add_from_req(&req);
                app.page = Page::Mock;
            }
            Act::CopyText(t, what) => {
                ctx.copy_text(t);
                app.toast(format!("{what} copied"));
            }
            Act::Decide(id, d) => {
                app.sh.decide(id, d);
                app.view.respond_draft = None;
            }
            Act::StartRespond(id) => app.view.respond_draft = Some((id, EditResp::blank())),
            Act::CancelRespond => app.view.respond_draft = None,
            Act::SaveBody(id, is_resp) => {
                let xs = app.sh.exchanges.lock().unwrap();
                let found = xs.iter().find(|x| x.id == id).and_then(|x| {
                    if is_resp {
                        x.resp
                            .as_ref()
                            .map(|r| decode_body(&r.headers, &r.body).unwrap_or_else(|_| r.body.clone()))
                    } else {
                        Some(decode_body(&x.req.headers, &x.req.body).unwrap_or_else(|_| x.req.body.clone()))
                    }
                });
                drop(xs);
                if let Some(bytes) = found {
                    let path = export_dir().join(format!(
                        "reqscope-{}-{}.bin",
                        if is_resp { "response" } else { "request" },
                        id
                    ));
                    match std::fs::write(&path, bytes) {
                        Ok(_) => app.toast(format!("Saved to {}", path.display())),
                        Err(e) => app.toast(format!("Couldn't save: {e}")),
                    }
                }
            }
        }
    }
}

fn filter_bar(app: &mut App, ui: &mut egui::Ui, p: &Pal) {
    let capturing = app.sh.capturing();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let controls_w = 225.0;
        let input_w = (ui.available_width() - controls_w).max(140.0);

        Frame::new()
            .fill(p.input_bg)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(3)
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(input_w);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.view.filter)
                            .frame(false)
                            .hint_text(
                                RichText::new("Filter by method, host, headers, status...")
                                    .color(p.dim),
                            )
                            .desired_width((input_w - 30.0).max(80.0)),
                    );
                    ui.label(RichText::new("?").strong().color(p.dim)).on_hover_text(
                        "Type words to match method, status, host, path or headers. Prefix with -word to hide matches.",
                    );
                });
            });

        let (total, shown) = {
            let xs = app.sh.exchanges.lock().unwrap();
            let terms = terms(&app.view.filter);
            (xs.len(), xs.iter().filter(|x| matches_filter(x, &terms)).count())
        };
        let count_text = if shown == total {
            format!("{total} requests")
        } else {
            format!("{shown}/{total}")
        };
        ui.label(RichText::new(count_text).size(12.0).color(p.text));

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let btn_sz = Vec2::splat(26.0);

            // Clear all
            if icon_button(
                ui,
                btn_sz,
                Icon::Trash,
                p.dim,
                p.card_hover,
                Color32::TRANSPARENT,
                "Clear captured traffic",
            )
            .clicked()
            {
                let ids: Vec<u64> = app.sh.breakpoints.lock().unwrap().keys().copied().collect();
                for id in ids {
                    app.sh.decide(id, Decision::Close);
                }
                app.sh.exchanges.lock().unwrap().clear();
                app.view.selected = None;
            }

            // Open export folder
            if icon_button(
                ui,
                btn_sz,
                Icon::Folder,
                p.text.gamma_multiply(0.85),
                p.card_hover,
                Color32::TRANSPARENT,
                "Open exports folder",
            )
            .clicked()
            {
                launch::open_folder(&export_dir());
            }

            // Export HAR
            if icon_button(
                ui,
                btn_sz,
                Icon::Save,
                p.text.gamma_multiply(0.85),
                p.card_hover,
                Color32::TRANSPARENT,
                "Export filtered traffic as HAR",
            )
            .clicked()
            {
                let terms = terms(&app.view.filter);
                let xs: Vec<Exchange> = app
                    .sh
                    .exchanges
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|x| matches_filter(x, &terms))
                    .cloned()
                    .collect();
                let har = to_har(&xs);
                let path = export_dir().join(format!("reqscope-{}.har", now_unix_ms() / 1000));
                match std::fs::write(&path, serde_json::to_string_pretty(&har).unwrap_or_default())
                {
                    Ok(_) => app.toast(format!("Saved {} requests to {}", xs.len(), path.display())),
                    Err(e) => app.toast(format!("Couldn't save: {e}")),
                }
            }

            // Sort order toggle
            if icon_button(
                ui,
                btn_sz,
                Icon::SortSwap,
                if app.view.reverse { p.info } else { p.text.gamma_multiply(0.85) },
                p.card_hover,
                Color32::TRANSPARENT,
                if app.view.reverse {
                    "Newest first (click for chronological)"
                } else {
                    "Chronological order (click for newest first)"
                },
            )
            .clicked()
            {
                app.view.reverse = !app.view.reverse;
            }

            // Pause / Resume
            if icon_button(
                ui,
                btn_sz,
                if capturing { Icon::Pause } else { Icon::Play },
                if capturing { p.text.gamma_multiply(0.9) } else { Color32::WHITE },
                if capturing { p.card_hover } else { p.accent },
                if capturing { Color32::TRANSPARENT } else { p.accent },
                if capturing {
                    "Pause capturing new requests"
                } else {
                    "Resume capturing requests"
                },
            )
            .clicked()
            {
                app.sh
                    .capture_paused
                    .store(capturing, std::sync::atomic::Ordering::Relaxed);
            }
        });
    });
}

fn terms(filter: &str) -> Vec<String> {
    filter
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect()
}

/// Empty state for the request list: says what the page is for and offers the
/// two actions that actually fill it, instead of leaving a blank panel.
fn empty_state_actions(ui: &mut egui::Ui, p: &Pal) -> Option<Page> {
    let mut goto = None;
    let avail = ui.available_size();
    ui.allocate_ui_with_layout(avail, Layout::top_down(Align::Center), |ui| {
        ui.add_space((avail.y * 0.22).max(24.0));
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::hover());
        super::draw_icon(ui.painter(), rect, Icon::Plug, p.dim.gamma_multiply(0.6), 3.0);
        ui.add_space(18.0);
        let text_w = (avail.x - 64.0).clamp(240.0, 400.0);
        ui.allocate_ui_with_layout(
            Vec2::new(text_w, 140.0),
            Layout::top_down(Align::Center),
            |ui| {
                ui.label(bold_text("No traffic yet", 21.0, p.text));
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Intercept a browser, terminal or phone and every request it makes will appear here.",
                        )
                        .size(14.0)
                        .color(p.dim),
                    )
                    .wrap(),
                );
                ui.add_space(18.0);
                ui.horizontal(|ui| {
                    if orange_button(ui, p, "Intercept a client").clicked() {
                        goto = Some(Page::Intercept);
                    }
                    if ui.button("Send a request").clicked() {
                        goto = Some(Page::Send);
                    }
                });
            },
        );
    });
    goto
}

fn table(app: &mut App, ui: &mut egui::Ui, p: &Pal) {
    let xs = app.sh.exchanges.lock().unwrap();
    if xs.is_empty() {
        drop(xs);
        // Always show the table column header strip at top, matching the reference View screen.
        Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(
                1.0_f32,
                if p.dark {
                    Color32::from_rgba_unmultiplied(0, 0, 0, 75)
                } else {
                    p.border
                },
            ))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    for (label, w) in [
                        ("Method", 58.0),
                        ("Status", 48.0),
                        ("Source", 56.0),
                        ("Host", 98.0),
                        ("Path and query", 120.0),
                    ] {
                        ui.add_sized(
                            [w, 18.0],
                            egui::Label::new(bold_text(label, 13.0, p.text)),
                        );
                    }
                });
            });
        if let Some(next) = empty_state_actions(ui, p) {
            app.page = next;
        }
        return;
    }

    let terms = terms(&app.view.filter);
    let mut rows: Vec<usize> = (0..xs.len()).filter(|i| matches_filter(&xs[*i], &terms)).collect();
    if app.view.reverse {
        rows.reverse();
    }
    let mut clicked = None;
    let mut key_nav: i32 = 0;
    ui.input(|i| {
        if i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::J) {
            key_nav = 1;
        }
        if i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::K) {
            key_nav = -1;
        }
    });
    if ui.ctx().memory(|m| m.focused().is_some()) {
        key_nav = 0;
    }
    let selected = app.view.selected;
    let mut scroll_to = None;
    if key_nav != 0 && !rows.is_empty() {
        let pos = rows
            .iter()
            .position(|i| Some(xs[*i].id) == selected)
            .map(|x| x as i32)
            .unwrap_or(-1);
        let next = (pos + key_nav).clamp(0, rows.len() as i32 - 1) as usize;
        if let Some(i) = rows.get(next) {
            clicked = Some(xs[*i].id);
            scroll_to = Some(next);
        }
    }

    let mut tb = TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .sense(Sense::click())
        .stick_to_bottom(!app.view.reverse)
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::exact(6.0))
        .column(Column::initial(72.0).at_least(52.0))
        .column(Column::initial(58.0).at_least(44.0))
        .column(Column::initial(84.0).at_least(50.0))
        .column(Column::initial(190.0).at_least(80.0).clip(true))
        .column(Column::remainder().at_least(100.0).clip(true));
    if let Some(r) = scroll_to {
        tb = tb.scroll_to_row(r, None);
    }
    let mut banners: Vec<(egui::Rect, String, bool)> = Vec::new();
    tb.header(30.0, |mut h| {
        for t in ["", "Method", "Status", "Source", "Host", "Path and query"] {
            h.col(|ui| {
                ui.painter().rect_filled(ui.max_rect(), 0, p.sidebar);
                ui.label(RichText::new(t).strong().size(12.5).color(p.text));
            });
        }
    })
    .body(|body| {
        body.rows(27.0, rows.len(), |mut row| {
            let x = &xs[rows[row.index()]];
            let is_selected = selected == Some(x.id);
            row.set_selected(is_selected);
            if x.kind == Kind::TlsFailure {
                // Failed TLS handshakes get a full-width notice row, like HTTP Toolkit.
                for _ in 0..6 {
                    row.col(|_| {});
                }
                let resp = row.response();
                banners.push((resp.rect, tls_failure_notice(x), is_selected));
                if resp.clicked() {
                    clicked = Some(x.id);
                }
                return;
            }
            let faded = matches!(x.state, State::Failed(_));
            row.col(|ui| {
                let r = ui.max_rect();
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(
                        r.min + Vec2::new(0.0, 2.0),
                        Vec2::new(4.0, r.height() - 4.0),
                    ),
                    1,
                    p.category(category(x)),
                );
            });
            row.col(|ui| {
                let (m, c) = match x.kind {
                    Kind::TlsFailure => ("TLS", p.bad),
                    Kind::WebSocket => ("WS", p.info),
                    Kind::Http => (x.req.method.as_str(), p.method(&x.req.method)),
                };
                ui.label(RichText::new(m).strong().monospace().color(c));
            });
            row.col(|ui| match (&x.state, &x.resp) {
                (State::Paused, _) => {
                    ui.label(RichText::new("PAUSE").strong().size(11.0).color(p.accent));
                }
                (State::Failed(_), _) => {
                    ui.label(RichText::new("ERR").strong().size(11.5).color(p.bad));
                }
                (_, Some(r)) => {
                    ui.label(RichText::new(r.status.to_string()).strong().color(p.status(r.status)));
                }
                _ => {
                    ui.add(egui::Spinner::new().size(13.0));
                }
            });
            row.col(|ui| {
                ui.label(RichText::new(&x.source).color(p.dim));
            });
            row.col(|ui| {
                let t = RichText::new(&x.req.host);
                ui.add(egui::Label::new(if faded { t.color(p.dim) } else { t }).truncate());
            });
            row.col(|ui| {
                if x.mocked_by.is_some() {
                    chip(ui, "mock", p.accent);
                }
                let text = RichText::new(&x.req.path).monospace().size(12.5);
                ui.add(egui::Label::new(text).truncate());
            });
            if row.response().clicked() {
                clicked = Some(x.id);
            }
        });
    });
    // Painted after the table so each notice covers the row's normal striping.
    let pointer = ui.ctx().pointer_hover_pos();
    for (rect, text, is_selected) in banners {
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let hovered = ui.clip_rect().contains_rect(rect)
            && pointer.is_some_and(|q| rect.contains(q));
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let fill = if is_selected {
            p.card_hover
        } else if hovered {
            p.card
        } else {
            p.bg
        };
        painter.rect_filled(rect, 0.0, fill);
        painter.rect_filled(
            rect,
            0.0,
            p.bad.gamma_multiply(if is_selected { 0.13 } else if hovered { 0.09 } else { 0.055 }),
        );
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), 1.0)),
            0.0,
            p.bad.gamma_multiply(0.75),
        );
        let mut job = egui::text::LayoutJob::default();
        job.append(
            &text,
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(13.0),
                color: p.text,
                italics: true,
                ..Default::default()
            },
        );
        let galley = ui.painter().layout_job(job);
        painter.galley(rect.center() - galley.size() / 2.0, galley, p.text);
    }
    drop(xs);
    if let Some(id) = clicked {
        if app.view.selected != Some(id) {
            app.view.detail_reset = true;
        }
        app.view.selected = Some(id);
    }
}

fn detail(app: &mut App, ui: &mut egui::Ui, p: &Pal, acts: &mut Vec<Act>) {
    let Some(id) = app.view.selected else {
        empty_state_icon(ui, p, Icon::ArrowLeft, "Select an exchange to see the full details.");
        return;
    };
    let sh = app.sh.clone();
    let ca_path = ca_cert_display(app);
    let detail_reset = std::mem::take(&mut app.view.detail_reset);
    let mut xs = sh.exchanges.lock().unwrap();
    let Some(x) = xs.iter_mut().find(|x| x.id == id) else {
        drop(xs);
        app.view.selected = None;
        return;
    };

    let modes = (app.view.req_mode, app.view.resp_mode);
    let stale = app
        .view
        .cache
        .as_ref()
        .map(|c| c.id != x.id || c.version != x.version || c.modes != modes)
        .unwrap_or(true);
    if stale {
        app.view.cache = Some(CacheEntry {
            id: x.id,
            version: x.version,
            modes,
            req: (!x.req.body.is_empty()).then(|| render_body(&x.req.headers, &x.req.body, modes.0)),
            resp: x
                .resp
                .as_ref()
                .filter(|r| !r.body.is_empty())
                .map(|r| render_body(&r.headers, &r.body, modes.1)),
        });
    }

    let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if detail_reset {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    scroll
        .show(ui, |ui| {
            if x.kind == Kind::TlsFailure {
                tls_failure_detail(ui, p, x, &ca_path);
                return;
            }
            summary(ui, p, x, acts);
            ui.add_space(10.0);

            if x.state == State::Paused {
                paused_editor(app, ui, p, x, acts);
                ui.add_space(10.0);
            }

            card(ui, p, |ui| {
                egui::CollapsingHeader::new(RichText::new("REQUEST").strong().size(13.0).color(p.dim))
                    .id_salt("req")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("req-sum").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                            ui.label(RichText::new("Method").color(p.dim));
                            ui.label(RichText::new(&x.req.method).strong().color(p.method(&x.req.method)));
                            ui.end_row();
                            ui.label(RichText::new("URL").color(p.dim));
                            ui.add(egui::Label::new(RichText::new(x.req.url()).monospace()).wrap().selectable(true));
                            ui.end_row();
                            if let Some((_, q)) = x.req.path.split_once('?') {
                                ui.label(RichText::new("Query").color(p.dim));
                                ui.vertical(|ui| {
                                    for part in q.split('&').filter(|s| !s.is_empty()) {
                                        let (k, v) = part.split_once('=').unwrap_or((part, ""));
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(k).monospace().strong());
                                            ui.label(RichText::new("=").color(p.dim));
                                            ui.add(egui::Label::new(RichText::new(v).monospace()).wrap());
                                        });
                                    }
                                });
                                ui.end_row();
                            }
                        });
                        ui.add_space(8.0);
                        section_title(ui, p, "Request headers");
                        headers_grid(ui, p, "req-h", &x.req.headers);
                    });
            });

            if let Some(view) = app.view.cache.as_ref().and_then(|c| c.req.clone()) {
                ui.add_space(10.0);
                card(ui, p, |ui| {
                    let (copy, save) = body_header(ui, p, "REQUEST BODY", &view, &mut app.view.req_mode);
                    if copy {
                        acts.push(Act::CopyText(view.text.clone(), "Body"));
                    }
                    if save {
                        acts.push(Act::SaveBody(id, false));
                    }
                    body_box(ui, p, "req-body", &view);
                });
            }

            ui.add_space(10.0);
            card(ui, p, |ui| {
                egui::CollapsingHeader::new(RichText::new("RESPONSE").strong().size(13.0).color(p.dim))
                    .id_salt("resp")
                    .default_open(true)
                    .show(ui, |ui| match (&x.state, &x.resp) {
                        (State::Failed(e), None) => {
                            ui.label(RichText::new("No response").strong().color(p.bad));
                            ui.add(egui::Label::new(e).wrap());
                        }
                        (_, Some(r)) => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{} {}", r.status, r.reason))
                                        .strong()
                                        .size(16.0)
                                        .color(p.status(r.status)),
                                );
                                if let Some(ms) = x.duration_ms {
                                    chip(ui, &human_ms(ms), p.dim);
                                }
                                chip(ui, &human_size(r.body.len()), p.dim);
                                if let Some(enc) = header(&r.headers, "content-encoding") {
                                    chip(ui, enc, p.info);
                                }
                            });
                            ui.add_space(6.0);
                            section_title(ui, p, "Response headers");
                            headers_grid(ui, p, "resp-h", &r.headers);
                        }
                        (State::Paused, None) => {
                            ui.label(RichText::new("Paused before it was sent. Edit it above.").color(p.accent));
                        }
                        _ => {
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new());
                                ui.label(RichText::new("Waiting for the server...").color(p.dim));
                            });
                        }
                    });
            });

            if let Some(view) = app.view.cache.as_ref().and_then(|c| c.resp.clone()) {
                ui.add_space(10.0);
                card(ui, p, |ui| {
                    let (copy, save) = body_header(ui, p, "RESPONSE BODY", &view, &mut app.view.resp_mode);
                    if copy {
                        acts.push(Act::CopyText(view.text.clone(), "Body"));
                    }
                    if save {
                        acts.push(Act::SaveBody(id, true));
                    }
                    body_box(ui, p, "resp-body", &view);
                });
            }

            if let Some(ms) = x.duration_ms {
                ui.add_space(10.0);
                card(ui, p, |ui| {
                    section_title(ui, p, "Timing");
                    ui.add_space(4.0);
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
                    ui.painter().rect_filled(rect, 3, p.input_bg);
                    let frac = (ms / 3000.0).clamp(0.02, 1.0) as f32;
                    let mut bar = rect;
                    bar.set_width(rect.width() * frac);
                    ui.painter().rect_filled(
                        bar,
                        3,
                        if ms < 300.0 {
                            p.ok
                        } else if ms < 1500.0 {
                            p.warn
                        } else {
                            p.bad
                        },
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Completed in {}", human_ms(ms))).color(p.dim));
                });
            }
        });
}

fn body_header(
    ui: &mut egui::Ui,
    p: &Pal,
    title: &str,
    view: &BodyView,
    mode: &mut BodyMode,
) -> (bool, bool) {
    let (mut copy, mut save) = (false, false);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong().size(13.0).color(p.dim));
        chip(ui, view.kind, p.info);
        let size = if view.raw_len != view.decoded_len {
            format!("{} ({} encoded)", human_size(view.decoded_len), human_size(view.raw_len))
        } else {
            human_size(view.raw_len)
        };
        ui.label(RichText::new(size).small().color(p.dim));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("Save").clicked() {
                save = true;
            }
            if ui.small_button("Copy").clicked() {
                copy = true;
            }
            ui.separator();
            for (m, l) in [
                (BodyMode::Hex, "Hex"),
                (BodyMode::Text, "Text"),
                (BodyMode::Auto, "Auto"),
            ] {
                if ui.selectable_label(*mode == m, l).clicked() {
                    *mode = m;
                }
            }
        });
    });
    ui.add_space(4.0);
    (copy, save)
}

fn summary(ui: &mut egui::Ui, p: &Pal, x: &Exchange, acts: &mut Vec<Act>) {
    card(ui, p, |ui| {
        ui.horizontal(|ui| {
            let (m, c) = match x.kind {
                Kind::TlsFailure => ("TLS", p.bad),
                Kind::WebSocket => ("WebSocket", p.info),
                Kind::Http => (x.req.method.as_str(), p.method(&x.req.method)),
            };
            ui.label(RichText::new(m).strong().size(17.0).color(c));
            match (&x.state, &x.resp) {
                (State::Paused, _) => {
                    chip(ui, "paused", p.accent);
                }
                (State::Failed(_), _) => {
                    chip(ui, "failed", p.bad);
                }
                (_, Some(r)) => {
                    chip(ui, &format!("{} {}", r.status, r.reason), p.status(r.status));
                }
                _ => {
                    chip(ui, "in progress", p.dim);
                }
            }
            if let Some(m) = &x.mocked_by {
                chip(ui, &format!("rule: {m}"), p.accent);
            }
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(RichText::new(x.req.url()).monospace().size(13.0))
                .wrap()
                .selectable(true),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("From {} ({})", x.source, x.client))
                .small()
                .color(p.dim),
        );
        if x.kind == Kind::Http {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Copy URL").clicked() {
                    acts.push(Act::CopyText(x.req.url(), "URL"));
                }
                if ui.button("Copy as cURL").clicked() {
                    acts.push(Act::CopyText(to_curl(&x.req), "cURL command"));
                }
                if accent_button(ui, p, "Edit & Resend").clicked() {
                    acts.push(Act::Resend(x.req.clone()));
                }
                if ui.button("Modify rule").clicked() {
                    acts.push(Act::MockRule(x.req.clone()));
                }
                if ui.button("Delete").clicked() {
                    acts.push(Act::Delete(x.id));
                }
            });
        }
    });
}

fn paused_editor(app: &mut App, ui: &mut egui::Ui, p: &Pal, x: &mut Exchange, acts: &mut Vec<Act>) {
    let id = x.id;
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(2.0_f32, p.accent))
        .corner_radius(4)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some((_, draft)) = app.view.respond_draft.as_mut().filter(|(d, _)| *d == id) {
                ui.label(RichText::new("Reply to this request directly").strong().size(15.5).color(p.accent));
                ui.label(RichText::new("The upstream server will not receive it.").color(p.dim));
                ui.add_space(6.0);
                resp_fields(ui, draft);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if orange_button(ui, p, "Send this reply").clicked() {
                        acts.push(Act::Decide(id, Decision::Respond(draft.clone())));
                    }
                    if ui.button("Back").clicked() {
                        acts.push(Act::CancelRespond);
                    }
                });
                return;
            }
            match x.pause.as_mut() {
                Some(Pause::Request(e)) => {
                    ui.label(RichText::new("Request paused").strong().size(15.5).color(p.accent));
                    ui.label(RichText::new("Edit the request before forwarding it upstream.").color(p.dim));
                    ui.add_space(6.0);
                    egui::Grid::new("edit-req").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Method");
                        ui.add(egui::TextEdit::singleline(&mut e.method).desired_width(110.0));
                        ui.end_row();
                        ui.label("URL");
                        ui.add(
                            egui::TextEdit::singleline(&mut e.url)
                                .desired_width(f32::INFINITY)
                                .font(egui::TextStyle::Monospace),
                        );
                        ui.end_row();
                    });
                    ui.label("Headers (one per line)");
                    ui.add(
                        egui::TextEdit::multiline(&mut e.headers)
                            .code_editor()
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                    ui.label("Body");
                    ui.add(
                        egui::TextEdit::multiline(&mut e.body)
                            .code_editor()
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);
                    let snapshot = e.clone();
                    ui.horizontal(|ui| {
                        if orange_button(ui, p, "Continue request").clicked() {
                            acts.push(Act::Decide(id, Decision::Continue(snapshot)));
                        }
                        if ui.button("Reply directly...").clicked() {
                            acts.push(Act::StartRespond(id));
                        }
                        if ui.button("Close connection").clicked() {
                            acts.push(Act::Decide(id, Decision::Close));
                        }
                    });
                }
                Some(Pause::Response(e)) => {
                    ui.label(RichText::new("Response paused").strong().size(15.5).color(p.accent));
                    ui.label(RichText::new("Edit the response before returning it to the client.").color(p.dim));
                    ui.add_space(6.0);
                    resp_fields(ui, e);
                    ui.add_space(6.0);
                    let snapshot = e.clone();
                    ui.horizontal(|ui| {
                        if orange_button(ui, p, "Return response").clicked() {
                            acts.push(Act::Decide(id, Decision::ContinueResponse(snapshot)));
                        }
                        if ui.button("Close connection").clicked() {
                            acts.push(Act::Decide(id, Decision::Close));
                        }
                    });
                }
                None => {
                    ui.label("Waiting...");
                }
            }
        });
}

fn resp_fields(ui: &mut egui::Ui, e: &mut EditResp) {
    ui.horizontal(|ui| {
        ui.label("Status");
        ui.add(egui::TextEdit::singleline(&mut e.status).desired_width(60.0));
        if let Ok(s) = e.status.trim().parse::<u16>() {
            ui.label(reason_phrase(s));
        }
    });
    ui.label("Headers (one per line)");
    ui.add(
        egui::TextEdit::multiline(&mut e.headers)
            .code_editor()
            .desired_rows(4)
            .desired_width(f32::INFINITY),
    );
    ui.label("Body");
    ui.add(
        egui::TextEdit::multiline(&mut e.body)
            .code_editor()
            .desired_rows(6)
            .desired_width(f32::INFINITY),
    );
}

// ---------------------------------------------------------------- failed TLS help

fn ca_cert_display(app: &App) -> String {
    let configured = app.sh.settings.read().unwrap().ca_cert_path.clone();
    if !configured.trim().is_empty() {
        configured
    } else {
        data_dir().join("ca.pem").display().to_string()
    }
}

/// One-line notice shown in place of a normal row when a TLS handshake failed.
fn tls_failure_notice(x: &Exchange) -> String {
    let msg = match &x.state {
        State::Failed(e) => e.to_ascii_lowercase(),
        _ => String::new(),
    };
    if msg.contains("closed tls handshake") || msg.contains("eof") {
        format!("Connection closed during the TLS handshake with {}", x.req.host)
    } else if msg.contains("didn't trust") || msg.contains("fatal alert") || msg.contains("certificate") {
        format!("Certificate rejected for connection to {}", x.req.host)
    } else {
        format!("TLS handshake failed for connection to {}", x.req.host)
    }
}

fn body_text(ui: &mut egui::Ui, p: &Pal, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(14.0).color(p.text)).wrap());
}

/// Full explanation for a failed HTTPS handshake: what happened, why, and the
/// concrete steps (with links) that fix it on each kind of client.
fn tls_failure_detail(ui: &mut egui::Ui, p: &Pal, x: &Exchange, ca_path: &str) {
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(
            1.0_f32,
            if p.dark {
                Color32::from_rgba_unmultiplied(0, 0, 0, 65)
            } else {
                p.border
            },
        ))
        .corner_radius(4)
        .inner_margin(Margin::same(22))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                ui.label(bold_text("FAILED HTTPS REQUEST", 20.0, p.dim));
            });

            ui.add_space(16.0);
            section_title(ui, p, "Details");
            ui.add_space(5.0);
            body_text(
                ui,
                p,
                "This connection was aborted, before any HTTP request was sent, because the client did not trust the ReqScope certificate.",
            );
            ui.add_space(12.0);
            let ip = x
                .client
                .rsplit_once(':')
                .map(|(a, _)| a)
                .filter(|a| !a.is_empty())
                .unwrap_or(x.client.as_str());
            body_text(
                ui,
                p,
                &format!("The request was sent by {ip} (a local network device)."),
            );

            ui.add_space(18.0);
            section_title(ui, p, "Cause");
            ui.add_space(5.0);
            body_text(
                ui,
                p,
                "This means that the client hasn't yet been fully configured to work with ReqScope. It has the proxy settings, but it doesn't trust our certificate authority (CA), so we can't intercept its HTTPS traffic.",
            );

            ui.add_space(18.0);
            section_title(ui, p, "Solutions");
            ui.add_space(5.0);
            body_text(
                ui,
                p,
                "To resolve this, you need to configure the client to trust your ReqScope CA.",
            );
            ui.add_space(8.0);
            body_text(
                ui,
                p,
                "How you do this depends on the specific client. Opening the certificate file on the device may prompt you to trust it device-wide, or you may need a specific option in the HTTP library or tool that's being used.",
            );
            ui.add_space(10.0);
            body_text(
                ui,
                p,
                "Your ReqScope certificate is stored on this machine at:",
            );
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(RichText::new(ca_path).monospace().size(12.5).color(p.info))
                    .wrap()
                    .selectable(true),
            );

            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                chip(ui, "ANDROID", p.ok);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "For Android devices, apps targeting API level 24+ ignore user-installed CA certificates by default. The app must opt in to user CAs, or you need a system certificate, which is only possible on rooted devices and emulators.",
                        )
                        .size(14.0)
                        .color(p.text),
                    )
                    .wrap(),
                );
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    RichText::new("Trusting user CA certificates in your own app is a small change, see")
                        .size(14.0)
                        .color(p.text),
                );
                ui.hyperlink_to(
                    RichText::new("the HTTP Toolkit docs").color(p.info),
                    "https://docs.httptoolkit.tech/",
                );
                ui.label(
                    RichText::new("for more details.")
                        .size(14.0)
                        .color(p.text),
                );
            });
            ui.add_space(8.0);
            body_text(
                ui,
                p,
                "Alternatively, ReqScope can install the certificate for you over ADB, using the Android device option on the Intercept page.",
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    RichText::new("Take a look at the")
                        .size(14.0)
                        .color(p.text),
                );
                ui.hyperlink_to(
                    RichText::new("Android interception guide").color(p.info),
                    "https://httptoolkit.com/docs/guides/android/",
                );
                ui.label(
                    RichText::new("for more information.")
                        .size(14.0)
                        .color(p.text),
                );
            });

            if let State::Failed(e) = &x.state {
                ui.add_space(18.0);
                ui.separator();
                ui.add_space(8.0);
                section_title(ui, p, "Handshake detail");
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(RichText::new(e).monospace().size(11.5).color(p.dim)).wrap(),
                );
            }
        });
}

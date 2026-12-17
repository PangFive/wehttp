//! "Intercept" page: pick a client to hook up to the proxy.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};

use super::{accent_button, bold_text, card_shadow, chip, draw_icon, icon_button, Icon, Pal};
use crate::adb;
use crate::launch::{self, Browser};
use crate::{App, Page};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Opt {
    Browser(Browser),
    Jvm,
    Terminal,
    ExistingTerminal,
    Android,
    Ios,
    Docker,
    Anything,
}

#[derive(Default)]
pub struct InterceptState {
    pub search: String,
    pub modal: Option<Opt>,
    pub launched: HashMap<Opt, u32>,
    pub installed: Option<HashMap<Browser, bool>>,
    pub android_ip: String,
    pub lan_ips: Vec<String>,
    pub android_browser_qr: bool,
    pub adb: AdbUi,
}

/// State for the "Android over USB (ADB)" section.
#[derive(Default)]
pub struct AdbUi {
    /// `None` until we've looked; `Some(None)` when adb isn't installed.
    pub path: Option<Option<PathBuf>>,
    pub devices: Vec<adb::Device>,
    pub error: Option<String>,
    pub busy: Option<String>,
    slot: Arc<Mutex<Vec<AdbEvent>>>,
    /// Phones currently pointed at ReqScope: (serial, port).
    pub active: Vec<(String, u16)>,
    pub last: Option<(String, adb::Activation)>,
}

enum AdbEvent {
    Listed(Option<PathBuf>, Result<Vec<adb::Device>, String>),
    Activated(String, u16, Result<adb::Activation, String>),
    Deactivated(String, Result<(), String>),
    Note(String),
}

struct Info {
    opt: Opt,
    title: &'static str,
    desc: &'static str,
    watermark: Watermark,
    color: Color32,
    tags: &'static str,
}

#[derive(Clone, Copy)]
enum Watermark {
    Chrome,
    Edge,
    Brave,
    Firefox,
    Jvm,
    TerminalFresh,
    TerminalExisting,
    Android,
    Ios,
    Docker,
    Anything,
}

fn options() -> Vec<Info> {
    vec![
        Info {
            opt: Opt::Browser(Browser::Chrome),
            title: "Chrome",
            desc: "Intercept a fresh independent Chrome window",
            watermark: Watermark::Chrome,
            color: Color32::from_rgb(0x2F, 0x8F, 0x5B),
            tags: "browser chrome google web chromium",
        },
        Info {
            opt: Opt::Browser(Browser::ChromeExisting),
            title: "Existing Chrome",
            desc: "Restart your own Chrome profile (logins, extensions) through ReqScope
Close Chrome first",
            watermark: Watermark::Chrome,
            color: Color32::from_rgb(0x2A, 0x7A, 0x4F),
            tags: "browser chrome google web existing profile",
        },
        Info {
            opt: Opt::Browser(Browser::Edge),
            title: "Edge",
            desc: "Intercept a fresh independent Edge window",
            watermark: Watermark::Edge,
            color: Color32::from_rgb(0x2B, 0x67, 0xB8),
            tags: "browser edge microsoft web",
        },
        Info {
            opt: Opt::Browser(Browser::Brave),
            title: "Brave",
            desc: "Intercept a fresh independent Brave window",
            watermark: Watermark::Brave,
            color: Color32::from_rgb(0xC9, 0x5C, 0x26),
            tags: "browser brave web",
        },
        Info {
            opt: Opt::Browser(Browser::Chromium),
            title: "Chromium",
            desc: "Intercept a fresh independent Chromium window",
            watermark: Watermark::Chrome,
            color: Color32::from_rgb(0x3B, 0x6E, 0xA5),
            tags: "browser chromium web",
        },
        Info {
            opt: Opt::Browser(Browser::Opera),
            title: "Opera",
            desc: "Intercept a fresh independent Opera window",
            watermark: Watermark::Brave,
            color: Color32::from_rgb(0xB8, 0x2B, 0x3A),
            tags: "browser opera web",
        },
        Info {
            opt: Opt::Browser(Browser::Firefox),
            title: "Firefox",
            desc: "Intercept a fresh independent Firefox window\nTrust CA on this PC for HTTPS",
            watermark: Watermark::Firefox,
            color: Color32::from_rgb(0xC7, 0x4B, 0x36),
            tags: "browser firefox mozilla web",
        },
        Info {
            opt: Opt::Browser(Browser::FirefoxDev),
            title: "Firefox Developer",
            desc: "Intercept a fresh Firefox Developer Edition window
Trust CA on this PC for HTTPS",
            watermark: Watermark::Firefox,
            color: Color32::from_rgb(0x3A, 0x5C, 0xB0),
            tags: "browser firefox developer edition mozilla web",
        },
        Info {
            opt: Opt::Browser(Browser::FirefoxNightly),
            title: "Firefox Nightly",
            desc: "Intercept a fresh Firefox Nightly window
Trust CA on this PC for HTTPS",
            watermark: Watermark::Firefox,
            color: Color32::from_rgb(0x4B, 0x3A, 0x9A),
            tags: "browser firefox nightly mozilla web",
        },
        Info {
            opt: Opt::Jvm,
            title: "Attach to JVM",
            desc: "Intercept any local Java, Kotlin or Clojure process with JVM proxy flags",
            watermark: Watermark::Jvm,
            color: Color32::from_rgb(0x2C, 0x6F, 0xA8),
            tags: "java jvm kotlin clojure scala maven gradle",
        },
        Info {
            opt: Opt::Terminal,
            title: "Fresh Terminal",
            desc: "Open a new terminal that intercepts all processes & Docker containers",
            watermark: Watermark::TerminalFresh,
            color: Color32::from_rgb(0x2E, 0x9E, 0x5B),
            tags: "terminal cmd shell curl node python git cli",
        },
        Info {
            opt: Opt::ExistingTerminal,
            title: "Existing Terminal",
            desc: "Intercept launched processes & Docker containers from an existing terminal window",
            watermark: Watermark::TerminalExisting,
            color: Color32::from_rgb(0x7C, 0x4D, 0xB8),
            tags: "terminal shell powershell bash paste env",
        },
        Info {
            opt: Opt::Android,
            title: "Android Device",
            desc: "Over USB (ADB): plug in and click, no Wi-Fi setup\nOr over Wi-Fi with a QR code",
            watermark: Watermark::Android,
            color: Color32::from_rgb(0x36, 0x99, 0x5E),
            tags: "android phone mobile device wifi qr usb adb cable",
        },
        Info {
            opt: Opt::Ios,
            title: "iOS via Manual Setup",
            desc: "Manually intercept all HTTP and HTTPS traffic from any iPhone or iPad",
            watermark: Watermark::Ios,
            color: Color32::from_rgb(0x6D, 0x74, 0x84),
            tags: "ios iphone ipad apple mobile device",
        },
        Info {
            opt: Opt::Docker,
            title: "Docker Container",
            desc: "Pass proxy & CA environment variables to intercept any Docker container",
            watermark: Watermark::Docker,
            color: Color32::from_rgb(0x24, 0x7C, 0xBE),
            tags: "docker container server linux",
        },
        Info {
            opt: Opt::Anything,
            title: "Anything else",
            desc: "Configure the proxy address and certificate manually in any app or device",
            watermark: Watermark::Anything,
            color: Color32::from_rgb(0xD4, 0x50, 0x26),
            tags: "manual anything proxy certificate other",
        },
    ]
}

fn opt_label(opt: Opt) -> &'static str {
    match opt {
        Opt::Browser(b) => b.name(),
        Opt::Jvm => "JVM",
        Opt::Terminal => "Fresh Terminal",
        Opt::ExistingTerminal => "Existing Terminal",
        Opt::Android => "Android",
        Opt::Ios => "iOS",
        Opt::Docker => "Docker",
        Opt::Anything => "Manual proxy",
    }
}

pub fn show(app: &mut App, ctx: &egui::Context, p: &Pal) {
    if app.intercept.installed.is_none() {
        let m = [
            Browser::Chrome,
            Browser::ChromeExisting,
            Browser::Edge,
            Browser::Brave,
            Browser::Chromium,
            Browser::Opera,
            Browser::Firefox,
            Browser::FirefoxDev,
            Browser::FirefoxNightly,
        ]
            .into_iter()
            .map(|b| (b, b.find().is_some()))
            .collect();
        app.intercept.installed = Some(m);
    }
    let status = app.sh.status.lock().unwrap().clone();
    let total = app.total_count;
    let listen_all = app.sh.settings.read().unwrap().listen_all;

    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.bg).inner_margin(Margin::symmetric(36, 30)))
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let full_w = ui.available_width();
                    let content_w = full_w.min(1180.0);
                    let side_pad = ((full_w - content_w) * 0.5).max(0.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if side_pad > 0.0 {
                            ui.add_space(side_pad);
                        }
                        ui.allocate_ui_with_layout(
                            Vec2::new(content_w, ui.available_height()),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                    let avail_w = content_w;
                    let col_gap = 32.0;
                    let half_w = ((avail_w - col_gap) * 0.5).max(260.0);

                    // Top two-column hero: title/description/search on left, CONNECTED SOURCES on right.
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = col_gap;

                        // Left column
                        let hero_h = 264.0;
                        ui.allocate_ui_with_layout(
                            Vec2::new(half_w, hero_h),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.label(bold_text("Intercept HTTP", 36.0, p.text));
                                ui.add_space(16.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "To collect & view HTTP traffic, you need to connect a source of traffic, like a browser, mobile device, or docker container.",
                                        )
                                        .size(16.0)
                                        .color(p.text.gamma_multiply(0.92)),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(12.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "Click an option below to connect a traffic source, or search for connectors that could work for you:",
                                        )
                                        .size(16.0)
                                        .color(p.text.gamma_multiply(0.92)),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(20.0);
                                Frame::new()
                                    .fill(p.input_bg)
                                    .stroke(Stroke::new(1.0_f32, p.border_strong))
                                    .corner_radius(3)
                                    .inner_margin(Margin::symmetric(12, 10))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let w = (ui.available_width()
                                                - if app.intercept.search.is_empty() { 0.0 } else { 26.0 })
                                                .max(120.0);
                                            ui.add(
                                                egui::TextEdit::singleline(&mut app.intercept.search)
                                                    .frame(false)
                                                    .hint_text(
                                                        RichText::new("Browsers, mobile, docker...")
                                                            .size(16.0)
                                                            .color(p.dim),
                                                    )
                                                    .font(FontId::proportional(16.0))
                                                    .desired_width(w),
                                            );
                                            if !app.intercept.search.is_empty()
                                                && icon_button(
                                                    ui,
                                                    Vec2::splat(20.0),
                                                    Icon::CloseX,
                                                    p.dim,
                                                    p.card_hover,
                                                    Color32::TRANSPARENT,
                                                    "Clear search",
                                                )
                                                .clicked()
                                            {
                                                app.intercept.search.clear();
                                            }
                                        });
                                    });
                            },
                        );

                        // Right column: CONNECTED SOURCES card (matches httptoolkit-ui ConnectedSources)
                        let (panel_rect, _) =
                            ui.allocate_exact_size(Vec2::new(half_w, hero_h), Sense::hover());
                        ui.painter().add(card_shadow(p).as_shape(panel_rect, CornerRadius::same(4)));
                        ui.painter().rect(
                            panel_rect,
                            CornerRadius::same(4),
                            p.card,
                            Stroke::new(
                                1.0_f32,
                                if p.dark {
                                    Color32::from_rgba_unmultiplied(0, 0, 0, 65)
                                } else {
                                    p.border
                                },
                            ),
                            StrokeKind::Inside,
                        );
                        let inner = panel_rect.shrink(20.0);
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(inner)
                                .layout(Layout::top_down(Align::Min)),
                        );
                        let cui = &mut child;
                        cui.horizontal(|ui| {
                            match (status.port, &status.error) {
                                (Some(port), _) => {
                                    let (dot, _) =
                                        ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                    ui.painter().circle_filled(dot.center(), 4.5, p.ok);
                                    ui.label(
                                        RichText::new(format!(
                                            "{}:{port}",
                                            if listen_all { "0.0.0.0" } else { "127.0.0.1" }
                                        ))
                                        .monospace()
                                        .size(12.5)
                                        .color(p.dim),
                                    );
                                }
                                (None, Some(e)) => {
                                    ui.label(RichText::new(e).size(12.5).color(p.bad));
                                }
                                _ => {
                                    ui.label(RichText::new("Starting proxy...").size(12.5).color(p.dim));
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(bold_text("CONNECTED SOURCES", 15.0, p.dim));
                            });
                        });
                        cui.add_space(14.0);
                        if app.intercept.launched.is_empty()
                            && app.intercept.adb.active.is_empty()
                            && total == 0
                        {
                            cui.add_space(58.0);
                            cui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("No active sources launched yet")
                                        .size(14.0)
                                        .color(p.dim.gamma_multiply(0.75)),
                                );
                            });
                        } else {
                            for (serial, port) in &app.intercept.adb.active {
                                cui.horizontal(|ui| {
                                    let (dot, _) =
                                        ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                    ui.painter().circle_filled(dot.center(), 3.5, p.ok);
                                    ui.label(bold_text(format!("Android ADB ({serial})"), 13.5, p.text));
                                    chip(ui, &format!(":{port}"), p.ok);
                                });
                            }
                            let mut entries: Vec<(Opt, u32)> =
                                app.intercept.launched.iter().map(|(&k, &v)| (k, v)).collect();
                            entries.sort_by_key(|(k, _)| opt_label(*k));
                            for (opt, count) in entries {
                                cui.horizontal(|ui| {
                                    let (dot, _) =
                                        ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                    ui.painter().circle_filled(dot.center(), 3.5, p.ok);
                                    ui.label(bold_text(opt_label(opt), 13.5, p.text));
                                    if count > 1 {
                                        chip(ui, &format!("x{count}"), p.info);
                                    }
                                });
                            }
                            if total > 0 {
                                cui.add_space(10.0);
                                cui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{total} request{} captured",
                                            if total == 1 { "" } else { "s" }
                                        ))
                                        .color(p.dim),
                                    );
                                    if ui
                                        .link(RichText::new("Open View →").color(p.info))
                                        .clicked()
                                    {
                                        app.page = Page::View;
                                    }
                                });
                            }
                        }
                    });

                    ui.add_space(32.0);

                    let q = app.intercept.search.to_ascii_lowercase();
                    let installed = app.intercept.installed.clone().unwrap_or_default();
                    let mut opts: Vec<Info> = options()
                        .into_iter()
                        // Niche browser variants only show up when they're actually installed.
                        .filter(|o| match o.opt {
                            Opt::Browser(
                                b @ (Browser::Chromium
                                | Browser::Opera
                                | Browser::FirefoxDev
                                | Browser::FirefoxNightly),
                            ) => installed.get(&b).copied().unwrap_or(false),
                            _ => true,
                        })
                        .filter(|o| {
                            q.trim().is_empty()
                                || q.split_whitespace().all(|w| {
                                    o.title.to_ascii_lowercase().contains(w)
                                        || o.desc.to_ascii_lowercase().contains(w)
                                        || o.tags.contains(w)
                                })
                        })
                        .collect();
                    // Sort available/activable interceptors first, matching httptoolkit-ui/src/components/intercept/intercept-page.tsx
                    opts.sort_by_key(|o| {
                        let avail = match o.opt {
                            Opt::Browser(b) => installed.get(&b).copied().unwrap_or(false),
                            _ => true,
                        };
                        if avail { 0u8 } else { 1u8 }
                    });
                    if opts.is_empty() {
                        ui.label(
                            RichText::new(
                                "Nothing matches that search. Try \"Anything else\" for manual setup.",
                            )
                            .color(p.dim),
                        );
                    }

                    let gap = 24.0;
                    let cols = ((avail_w + gap) / (230.0 + gap)).floor().clamp(1.0, 4.0) as usize;
                    let w = (avail_w - gap * (cols as f32 - 1.0)) / cols as f32;
                    let mut clicked = None;
                    for row in opts.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for o in row {
                                if option_card(app, ui, p, o, w) {
                                    clicked = Some(o.opt);
                                }
                            }
                        });
                        ui.add_space(gap - ui.spacing().item_spacing.y);
                    }
                    if let Some(opt) = clicked {
                        activate(app, opt, status.port);
                    }
                            },
                        );
                    });
                });
        });

    if let Some(opt) = app.intercept.modal {
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("intercept-modal")).show(ctx, |ui| {
            ui.set_width(580.0);
            modal_body(app, ui, p, opt, status.port.unwrap_or(0));
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if accent_button(ui, p, "Done").clicked() {
                    close = true;
                }
            });
        });
        if close || modal.should_close() {
            app.intercept.modal = None;
        }
    }
}

fn draw_watermark(
    painter: &egui::Painter,
    rect: Rect,
    kind: Watermark,
    color: Color32,
    bg_cut: Color32,
) {
    let clipped = painter.with_clip_rect(rect);
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 82);
    let fill_soft = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 48);
    let c = Pos2::new(rect.max.x - 42.0, rect.max.y - 36.0);

    match kind {
        Watermark::Chrome => {
            clipped.circle_filled(c, 52.0, fill);
            clipped.circle_stroke(c, 22.0, Stroke::new(5.0_f32, bg_cut));
            clipped.circle_filled(c, 16.0, fill);
            clipped.line_segment(
                [c + Vec2::new(0.0, -22.0), c + Vec2::new(50.0, -22.0)],
                Stroke::new(4.5_f32, bg_cut),
            );
            clipped.line_segment(
                [c + Vec2::new(-19.0, 11.0), c + Vec2::new(-44.0, -32.0)],
                Stroke::new(4.5_f32, bg_cut),
            );
            clipped.line_segment(
                [c + Vec2::new(19.0, 11.0), c + Vec2::new(-6.0, 54.0)],
                Stroke::new(4.5_f32, bg_cut),
            );
        }
        Watermark::Edge => {
            clipped.circle_filled(c, 52.0, fill);
            clipped.circle_filled(c + Vec2::new(-10.0, 10.0), 22.0, bg_cut);
            clipped.circle_stroke(
                c + Vec2::new(6.0, -6.0),
                32.0,
                Stroke::new(11.0_f32, fill_soft),
            );
        }
        Watermark::Brave => {
            let pts = vec![
                c + Vec2::new(0.0, -50.0),
                c + Vec2::new(40.0, -32.0),
                c + Vec2::new(34.0, 20.0),
                c + Vec2::new(0.0, 50.0),
                c + Vec2::new(-34.0, 20.0),
                c + Vec2::new(-40.0, -32.0),
            ];
            clipped.add(egui::Shape::convex_polygon(pts, fill, Stroke::NONE));
            clipped.line_segment(
                [c + Vec2::new(-18.0, -10.0), c + Vec2::new(0.0, 12.0)],
                Stroke::new(5.0_f32, bg_cut),
            );
            clipped.line_segment(
                [c + Vec2::new(18.0, -10.0), c + Vec2::new(0.0, 12.0)],
                Stroke::new(5.0_f32, bg_cut),
            );
        }
        Watermark::Firefox => {
            clipped.circle_filled(c, 50.0, fill);
            clipped.circle_filled(c + Vec2::new(8.0, -6.0), 24.0, bg_cut);
            clipped.circle_filled(c + Vec2::new(14.0, -12.0), 14.0, fill);
        }
        Watermark::Jvm => {
            // Stylized cup + rising steam curves
            let st = Stroke::new(4.5_f32, fill);
            clipped.rect_stroke(
                Rect::from_center_size(c + Vec2::new(-4.0, 18.0), Vec2::new(48.0, 32.0)),
                CornerRadius::same(10),
                st,
                StrokeKind::Middle,
            );
            clipped.circle_stroke(c + Vec2::new(26.0, 18.0), 10.0, st);
            for dx in [-14.0, 0.0, 14.0] {
                clipped.line_segment(
                    [c + Vec2::new(dx, -6.0), c + Vec2::new(dx - 5.0, -24.0)],
                    st,
                );
                clipped.line_segment(
                    [c + Vec2::new(dx - 5.0, -24.0), c + Vec2::new(dx + 4.0, -40.0)],
                    st,
                );
            }
        }
        Watermark::TerminalFresh | Watermark::TerminalExisting => {
            // Bold angled terminal slash/ribbon matching the screenshot's bottom accent
            let pts = vec![
                c + Vec2::new(-54.0, -30.0),
                c + Vec2::new(-28.0, -30.0),
                c + Vec2::new(34.0, 46.0),
                c + Vec2::new(8.0, 46.0),
            ];
            clipped.add(egui::Shape::convex_polygon(pts, fill, Stroke::NONE));
            clipped.text(
                c + Vec2::new(12.0, -12.0),
                Align2::CENTER_CENTER,
                if matches!(kind, Watermark::TerminalFresh) { ">_" } else { "$_" },
                FontId::monospace(34.0),
                fill,
            );
        }
        Watermark::Android => {
            clipped.circle_filled(c + Vec2::new(0.0, 18.0), 42.0, fill);
            clipped.circle_filled(c + Vec2::new(-16.0, 6.0), 4.5, bg_cut);
            clipped.circle_filled(c + Vec2::new(16.0, 6.0), 4.5, bg_cut);
            clipped.line_segment(
                [c + Vec2::new(-18.0, -16.0), c + Vec2::new(-30.0, -36.0)],
                Stroke::new(5.0_f32, fill),
            );
            clipped.line_segment(
                [c + Vec2::new(18.0, -16.0), c + Vec2::new(30.0, -36.0)],
                Stroke::new(5.0_f32, fill),
            );
        }
        Watermark::Ios => {
            clipped.circle_filled(c + Vec2::new(-14.0, 10.0), 30.0, fill);
            clipped.circle_filled(c + Vec2::new(14.0, 10.0), 30.0, fill);
            clipped.circle_filled(c + Vec2::new(40.0, 6.0), 16.0, bg_cut);
            clipped.line_segment(
                [c + Vec2::new(0.0, -22.0), c + Vec2::new(12.0, -40.0)],
                Stroke::new(6.0_f32, fill),
            );
        }
        Watermark::Docker => {
            for (dx, dy) in [(-32.0, 6.0), (-10.0, 6.0), (12.0, 6.0), (-10.0, -16.0), (12.0, -16.0)] {
                clipped.rect_filled(
                    Rect::from_center_size(c + Vec2::new(dx, dy), Vec2::splat(17.0)),
                    CornerRadius::same(2),
                    fill,
                );
            }
            clipped.rect_filled(
                Rect::from_center_size(c + Vec2::new(-4.0, 28.0), Vec2::new(82.0, 18.0)),
                CornerRadius::same(8),
                fill_soft,
            );
        }
        Watermark::Anything => {
            let icon_rect = Rect::from_center_size(c, Vec2::splat(76.0));
            draw_icon(&clipped, icon_rect, Icon::Plug, fill, 5.5);
        }
    }
}

fn option_card(app: &App, ui: &mut egui::Ui, p: &Pal, o: &Info, w: f32) -> bool {
    let h = 192.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let available = match o.opt {
        Opt::Browser(b) => app
            .intercept
            .installed
            .as_ref()
            .and_then(|m| m.get(&b).copied())
            .unwrap_or(false),
        _ => true,
    };
    let hovered = resp.hovered() && available;
    let fill = if hovered { p.card_hover } else { p.card };
    let border = if hovered {
        p.border_strong
    } else if p.dark {
        Color32::from_rgba_unmultiplied(0, 0, 0, 65)
    } else {
        p.border
    };

    ui.painter()
        .add(card_shadow(p).as_shape(rect, CornerRadius::same(4)));
    ui.painter().rect(
        rect,
        CornerRadius::same(4),
        fill,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    draw_watermark(ui.painter(), rect, o.watermark, o.color, fill);

    let inner = rect.shrink(18.0);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    let cui = &mut child;
    if !available {
        cui.multiply_opacity(0.45);
    }
    cui.horizontal(|ui| {
        ui.label(bold_text(o.title, 18.0, p.text));
        if o.opt == Opt::Android && !app.intercept.adb.active.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                chip(ui, "ADB Active", p.ok);
            });
        } else if let Some(n) = app.intercept.launched.get(&o.opt) {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                chip(ui, &format!("Activated x{n}"), p.ok);
            });
        }
    });
    cui.add_space(8.0);
    cui.add(
        egui::Label::new(
            RichText::new(o.desc)
                .size(13.5)
                .color(p.text.gamma_multiply(0.90)),
        )
        .wrap(),
    );
    if !available {
        cui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            chip(ui, "Not installed", p.dim);
        });
    }
    if available {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn activate(app: &mut App, opt: Opt, port: Option<u16>) {
    let Some(port) = port else {
        app.toast("The proxy isn't running yet. Check the port on the Settings page.");
        return;
    };
    let result = match opt {
        Opt::Browser(b) => launch::launch_browser(
            b,
            port,
            &app.sh.data_dir,
            app.sh.spki_fingerprint().as_deref(),
        )
            .map(|_| format!("{} is opening. Its traffic will appear on the View page.", b.name())),
        Opt::Terminal => launch::launch_terminal(port, app.sh.cert_path().as_deref())
            .map(|_| "A new terminal is opening with the proxy already set.".to_string()),
        _ => {
            app.intercept.modal = Some(opt);
            return;
        }
    };
    match result {
        Ok(msg) => {
            *app.intercept.launched.entry(opt).or_insert(0) += 1;
            app.toast(msg);
        }
        Err(e) => app.toast(e),
    }
}

fn local_ip() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("10.255.255.255:1")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}

fn detect_lan_ips() -> Vec<String> {
    let mut ips = Vec::new();
    let primary = local_ip();
    if primary != "127.0.0.1" {
        ips.push(primary);
    }
    // Probe common gateways / public routes to pick up active LAN IPv4 addresses cleanly.
    for target in ["8.8.8.8:80", "1.1.1.1:80", "192.168.1.1:80", "192.168.0.1:80"] {
        if let Ok(s) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if s.connect(target).is_ok() {
                if let Ok(a) = s.local_addr() {
                    let s = a.ip().to_string();
                    if s != "127.0.0.1" && !ips.contains(&s) {
                        ips.push(s);
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(out) = std::process::Command::new("ipconfig")
            .creation_flags(0x0800_0000)
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if line.contains("IPv4") {
                    if let Some((_, rhs)) = line.split_once(':') {
                        let ip = rhs.trim().trim_end_matches("(Preferred)").trim().to_string();
                        if ip.parse::<std::net::Ipv4Addr>().is_ok()
                            && !ip.starts_with("127.")
                            && !ip.starts_with("169.254.")
                            && !ips.contains(&ip)
                        {
                            ips.push(ip);
                        }
                    }
                }
            }
        }
    }
    if ips.is_empty() {
        ips.push("127.0.0.1".into());
    }
    ips
}

fn draw_qr(ui: &mut egui::Ui, data: &str, size_px: f32) {
    let Ok(code) = qrcode::QrCode::new(data.as_bytes()) else {
        ui.label("Could not generate QR code");
        return;
    };
    let n = code.width();
    let quiet = 4usize;
    let total = n + quiet * 2;
    let cell = (size_px / total as f32).floor().max(2.0);
    let actual = cell * total as f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(actual), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), Color32::WHITE);
    for y in 0..n {
        for x in 0..n {
            if code[(x, y)] == qrcode::Color::Dark {
                let min = Pos2::new(
                    rect.min.x + (x + quiet) as f32 * cell,
                    rect.min.y + (y + quiet) as f32 * cell,
                );
                painter.rect_filled(
                    Rect::from_min_size(min, Vec2::splat(cell)),
                    0,
                    Color32::BLACK,
                );
            }
        }
    }
}

fn code_block(ui: &mut egui::Ui, p: &Pal, id: &str, text: &str) -> bool {
    let mut copy = false;
    Frame::new()
        .fill(p.code_bg)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(3)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                egui::ScrollArea::horizontal()
                    .id_salt(id)
                    .max_width(ui.available_width() - 60.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new(text).monospace());
                    });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if ui.small_button("Copy").clicked() {
                        copy = true;
                    }
                });
            });
        });
    if copy {
        ui.ctx().copy_text(text.to_string());
    }
    copy
}

fn step(ui: &mut egui::Ui, p: &Pal, n: usize, text: &str) {
    ui.horizontal_top(|ui| {
        ui.label(RichText::new(format!("{n}.")).strong().color(p.accent));
        ui.add(egui::Label::new(text).wrap());
    });
}

fn cert_buttons(app: &mut App, ui: &mut egui::Ui) {
    let Some(cert) = app.sh.cert_path() else {
        ui.label("The certificate couldn't be created, so HTTPS can't be read.");
        return;
    };
    ui.horizontal_wrapped(|ui| {
        if ui.button("Save a copy of the certificate").clicked() {
            let dest = crate::model::export_dir().join("reqscope-ca.pem");
            match std::fs::copy(&cert, &dest) {
                Ok(_) => app.toast(format!("Saved to {}", dest.display())),
                Err(e) => app.toast(format!("Couldn't save: {e}")),
            }
        }
        if ui.button("Open its folder").clicked() {
            if let Some(d) = cert.parent() {
                launch::open_folder(d);
            }
        }
        #[cfg(windows)]
        if ui.button("Trust it on this PC").clicked() {
            let sh = app.sh.clone();
            std::thread::spawn(move || match launch::trust_certificate(&cert) {
                Ok(m) | Err(m) => sh.notice(m),
            });
        }
    });
}

fn modal_body(app: &mut App, ui: &mut egui::Ui, p: &Pal, opt: Opt, port: u16) {
    let cert = app.sh.cert_path();
    match opt {
        Opt::ExistingTerminal => {
            ui.heading("Use an existing terminal");
            ui.label(
                RichText::new("Paste these lines. Programs started from that terminal afterwards send their traffic here.")
                    .color(p.dim),
            );
            let (cmd, ps, sh) = launch::paste_commands(port, cert.as_deref());
            ui.add_space(6.0);
            ui.label(RichText::new("Command Prompt").strong());
            if code_block(ui, p, "cmd", &cmd) {
                app.toast("Copied");
            }
            ui.label(RichText::new("PowerShell").strong());
            if code_block(ui, p, "ps", &ps) {
                app.toast("Copied");
            }
            ui.label(RichText::new("bash / zsh").strong());
            if code_block(ui, p, "sh", &sh) {
                app.toast("Copied");
            }
            #[cfg(windows)]
            {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Windows curl.exe note: add --ssl-no-revoke for HTTPS (Schannel skips CRL check for local CAs). Node, Python & Git work automatically.")
                        .small()
                        .color(p.warn),
                );
            }
        }
        Opt::Jvm => {
            ui.heading("Attach to a JVM process");
            ui.label(
                RichText::new("Pass these flags when starting Java, Kotlin, Scala or Clojure apps:")
                    .color(p.dim),
            );
            ui.add_space(6.0);
            let flags = format!(
                "-Dhttp.proxyHost=127.0.0.1 -Dhttp.proxyPort={port} \\\n-Dhttps.proxyHost=127.0.0.1 -Dhttps.proxyPort={port}"
            );
            if code_block(ui, p, "jvm-flags", &flags) {
                app.toast("Copied");
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new("To trust HTTPS in the JVM, import ReqScope's CA certificate into a truststore with keytool or trust it on this PC:")
                    .color(p.dim),
            );
            let kt = format!(
                "keytool -importcert -alias reqscope -file \"{}\" -keystore reqscope.jks -storepass changeit -noprompt",
                cert.as_ref().map(|c| c.display().to_string()).unwrap_or_default()
            );
            if code_block(ui, p, "jvm-kt", &kt) {
                app.toast("Copied");
            }
            ui.add_space(4.0);
            cert_buttons(app, ui);
        }
        Opt::Android => {
            if app.intercept.lan_ips.is_empty() {
                app.intercept.lan_ips = detect_lan_ips();
                app.intercept.android_ip = app
                    .intercept
                    .lan_ips
                    .first()
                    .cloned()
                    .unwrap_or_else(local_ip);
            }
            let listen_all = app.sh.settings.read().unwrap().listen_all;
            ui.heading("Android");
            adb_section(app, ui, p, port);
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new("Or over Wi-Fi with a QR code").strong());
            ui.add_space(4.0);
            if !listen_all {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Proxy only listens on 127.0.0.1 right now.")
                            .color(p.warn),
                    );
                    if accent_button(ui, p, "Enable Wi-Fi / LAN access").clicked() {
                        app.sh.settings.write().unwrap().listen_all = true;
                        app.sh.save_settings();
                        let _ = app.port_tx.send((port, true));
                    }
                });
                ui.add_space(6.0);
            }

            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut app.intercept.android_browser_qr,
                    false,
                    "Android Companion App (VPN)",
                );
                ui.selectable_value(
                    &mut app.intercept.android_browser_qr,
                    true,
                    "Direct Browser Setup (No App)",
                );
            });
            ui.add_space(8.0);

            if app.intercept.lan_ips.len() > 1 {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Preferred LAN IP").color(p.dim));
                    egui::ComboBox::from_id_salt("android-lan-ip")
                        .width(190.0)
                        .selected_text(&app.intercept.android_ip)
                        .show_ui(ui, |ui| {
                            for ip in &app.intercept.lan_ips {
                                ui.selectable_value(&mut app.intercept.android_ip, ip.clone(), ip);
                            }
                        });
                    if ui.small_button("Refresh").clicked() {
                        app.intercept.lan_ips = detect_lan_ips();
                    }
                });
                ui.add_space(6.0);
            }

            let ip = app.intercept.android_ip.clone();
            let qr_url = if app.intercept.android_browser_qr {
                format!("http://{ip}:{port}/android")
            } else {
                // Build exact companion-app pairing QR:
                // https://android.httptoolkit.tech/connect/?data=<urlSafeBase64(JSON)>
                let mut addrs = vec![ip.clone()];
                for other in &app.intercept.lan_ips {
                    if !addrs.contains(other) {
                        addrs.push(other.clone());
                    }
                }
                let spki = app
                    .sh
                    .ca
                    .read()
                    .unwrap()
                    .as_ref()
                    .map(|c| c.spki_fingerprint.clone())
                    .unwrap_or_default();
                let payload = serde_json::json!({
                    "addresses": addrs,
                    "port": port,
                    "certFingerprint": spki,
                })
                .to_string();
                use base64::Engine;
                let encoded = base64::engine::general_purpose::STANDARD
                    .encode(payload.as_bytes())
                    .replace('+', "-")
                    .replace('/', "_");
                format!("https://android.httptoolkit.tech/connect/?data={encoded}")
            };

            ui.horizontal_top(|ui| {
                draw_qr(ui, &qr_url, 224.0);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    if !app.intercept.android_browser_qr {
                        ui.label(
                            RichText::new("Scan with the HTTP Toolkit Android app")
                                .strong()
                                .size(15.0),
                        );
                        ui.add_space(4.0);
                        step(ui, p, 1, "Connect your Android phone to the same Wi-Fi network as this PC.");
                        step(ui, p, 2, "Open the HTTP Toolkit Android app (or scan with your camera) and scan this QR code.");
                        step(ui, p, 3, "The app will fetch ReqScope's CA from android.httptoolkit.tech/config, verify the SPKI fingerprint, and start the local VPN.");
                        step(ui, p, 4, "Approve the VPN prompt and install the User CA certificate if asked.");
                    } else {
                        ui.label(
                            RichText::new("Scan with any Android camera (no app needed)")
                                .strong()
                                .size(15.0),
                        );
                        ui.add_space(4.0);
                        step(ui, p, 1, "Connect your phone to the same Wi-Fi network as this PC.");
                        step(ui, p, 2, "Scan the QR code to open ReqScope's Android setup page in Chrome.");
                        step(ui, p, 3, "Tap Download CA Certificate (.crt) and install it under Settings > Security > CA certificate.");
                        step(ui, p, 4, &format!("Set Wi-Fi manual proxy to {ip} port {port}."));
                    }
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Listening on 0.0.0.0:{port}  |  Allow port {port} in Windows Firewall if blocked."))
                            .small()
                            .color(p.dim),
                    );
                });
            });
            ui.add_space(8.0);
            if code_block(ui, p, "android-url", &qr_url) {
                app.toast("QR link copied");
            }
        }
        Opt::Ios => {
            let ip = local_ip();
            let listen_all = app.sh.settings.read().unwrap().listen_all;
            ui.heading("Capture an iPhone or iPad");
            if !listen_all {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("The proxy only listens to this computer right now.").color(p.warn));
                    if accent_button(ui, p, "Let other devices connect").clicked() {
                        app.sh.settings.write().unwrap().listen_all = true;
                        app.sh.save_settings();
                        let _ = app.port_tx.send((port, true));
                    }
                });
            }
            ui.add_space(4.0);
            step(ui, p, 1, "Connect the device to the same Wi-Fi network as this computer.");
            step(ui, p, 2, &format!("In the device's Wi-Fi settings, set a manual proxy: server {ip}, port {port}."));
            step(ui, p, 3, &format!("On the device, open http://{ip}:{port}/certificate.crt and install the profile."));
            step(ui, p, 4, "On iOS: Settings > General > VPN & Device Management to install, then Settings > General > About > Certificate Trust Settings to enable it.");
            step(ui, p, 5, "Open any app or browser on the device. Its requests appear on the View page.");
        }
        Opt::Docker => {
            ui.heading("Capture a Docker container");
            ui.label(
                RichText::new("Start the container with these flags. host.docker.internal points back at this computer.")
                    .color(p.dim),
            );
            let text = format!(
                "docker run \\\n  -e HTTP_PROXY=http://host.docker.internal:{port} \\\n  -e HTTPS_PROXY=http://host.docker.internal:{port} \\\n  -e SSL_CERT_FILE=/reqscope-ca.pem \\\n  -e NODE_EXTRA_CA_CERTS=/reqscope-ca.pem \\\n  -e REQUESTS_CA_BUNDLE=/reqscope-ca.pem \\\n  -v \"{}:/reqscope-ca.pem:ro\" \\\n  --add-host host.docker.internal:host-gateway \\\n  your-image",
                cert.as_ref().map(|c| c.display().to_string()).unwrap_or_default()
            );
            if code_block(ui, p, "docker", &text) {
                app.toast("Copied");
            }
            ui.label(
                RichText::new("Docker runs outside loopback, so turn on \"Let other devices connect\" in Settings.")
                    .small()
                    .color(p.dim),
            );
        }
        Opt::Anything | Opt::Browser(_) | Opt::Terminal => {
            ui.heading("Set it up by hand");
            ui.label(RichText::new("Any app that supports an HTTP proxy can be captured.").color(p.dim));
            ui.add_space(6.0);
            egui::Grid::new("manual").num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
                ui.label(RichText::new("Proxy address").strong());
                ui.label(RichText::new(format!("127.0.0.1:{port}")).monospace());
                ui.end_row();
                ui.label(RichText::new("Certificate").strong());
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            cert.as_ref()
                                .map(|c| c.display().to_string())
                                .unwrap_or_else(|| "not available".into()),
                        )
                        .monospace(),
                    )
                    .wrap(),
                );
                ui.end_row();
                if let Ok(ca) = &*app.sh.ca.read().unwrap() {
                    ui.label(RichText::new("Fingerprint").strong());
                    ui.add(egui::Label::new(RichText::new(&ca.fingerprint).monospace().small()).wrap());
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            step(ui, p, 1, "Point the app's HTTP and HTTPS proxy at the address above.");
            step(ui, p, 2, "Trust the certificate so HTTPS can be decrypted.");
            step(ui, p, 3, "Use the app. Its traffic appears on the View page.");
            ui.add_space(4.0);
            cert_buttons(app, ui);
        }
    }
}


// ---------------------------------------------------------------- Android over USB

fn adb_job(app: &App, job: impl FnOnce() -> AdbEvent + Send + 'static) {
    let slot = app.intercept.adb.slot.clone();
    let sh = app.sh.clone();
    std::thread::spawn(move || {
        let ev = job();
        slot.lock().unwrap().push(ev);
        sh.repaint();
    });
}

fn adb_refresh(app: &mut App) {
    app.intercept.adb.busy = Some("Looking for phones…".into());
    adb_job(app, || {
        let path = adb::find_adb();
        let devices = match &path {
            Some(p) => adb::devices(p),
            None => Ok(Vec::new()),
        };
        AdbEvent::Listed(path, devices)
    });
}

fn adb_poll(app: &mut App) {
    let events: Vec<AdbEvent> = std::mem::take(&mut *app.intercept.adb.slot.lock().unwrap());
    for ev in events {
        app.intercept.adb.busy = None;
        match ev {
            AdbEvent::Listed(path, devs) => {
                app.intercept.adb.path = Some(path);
                match devs {
                    Ok(d) => {
                        app.intercept.adb.devices = d;
                        app.intercept.adb.error = None;
                    }
                    Err(e) => app.intercept.adb.error = Some(e),
                }
            }
            AdbEvent::Activated(serial, port, res) => match res {
                Ok(a) => {
                    let a2 = &mut app.intercept.adb;
                    if !a2.active.iter().any(|(s, _)| s == &serial) {
                        a2.active.push((serial.clone(), port));
                    }
                    adb::save_active(&app.sh.data_dir, &a2.active);
                    a2.last = Some((serial, a));
                    *app.intercept.launched.entry(Opt::Android).or_insert(0) += 1;
                    app.toast("Phone connected over USB — its traffic now goes through ReqScope");
                }
                Err(e) => {
                    app.intercept.adb.error = Some(e.clone());
                    app.toast(e);
                }
            },
            AdbEvent::Deactivated(serial, res) => {
                let a2 = &mut app.intercept.adb;
                a2.active.retain(|(s, _)| s != &serial);
                adb::save_active(&app.sh.data_dir, &a2.active);
                if a2.last.as_ref().map(|(s, _)| s == &serial).unwrap_or(false) {
                    a2.last = None;
                }
                if let Some(n) = app.intercept.launched.get_mut(&Opt::Android) {
                    *n = n.saturating_sub(1);
                    if *n == 0 {
                        app.intercept.launched.remove(&Opt::Android);
                    }
                }
                match res {
                    Ok(()) => app.toast("Phone disconnected — its proxy is back to normal"),
                    Err(e) => app.toast(format!("Couldn't fully reset the phone: {e}")),
                }
            }
            AdbEvent::Note(m) => app.toast(m),
        }
    }
}

fn adb_section(app: &mut App, ui: &mut egui::Ui, p: &Pal, port: u16) {
    adb_poll(app);
    if app.intercept.adb.path.is_none() && app.intercept.adb.busy.is_none() {
        adb_refresh(app);
    }

    Frame::new()
        .fill(p.card_alt)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(4)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Over USB (ADB)").strong());
                chip(ui, "recommended", p.ok);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let busy = app.intercept.adb.busy.is_some();
                    if ui.add_enabled(!busy, egui::Button::new("Refresh").small()).clicked() {
                        adb_refresh(app);
                    }
                });
            });
            ui.label(
                RichText::new("No Wi-Fi setup: traffic goes through the USB cable. Needs USB debugging on (Settings > Developer options).")
                    .size(12.0)
                    .color(p.dim),
            );
            ui.add_space(6.0);

            if let Some(b) = &app.intercept.adb.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(b).color(p.dim));
                });
            }
            if let Some(e) = &app.intercept.adb.error {
                ui.label(RichText::new(e).size(12.0).color(p.bad));
            }

            match app.intercept.adb.path.clone() {
                None => {}
                Some(None) => {
                    ui.label(RichText::new("adb isn't installed. Install Android SDK Platform-Tools and add it to PATH (or set ANDROID_HOME), then press Refresh.").color(p.warn));
                }
                Some(Some(adb_path)) => {
                    let devices = app.intercept.adb.devices.clone();
                    if devices.is_empty() && app.intercept.adb.busy.is_none() {
                        ui.label(RichText::new("No phone found. Plug it in with a data cable, unlock it, and accept \"Allow USB debugging\".").color(p.dim));
                    }
                    for d in devices {
                        let active_port = app
                            .intercept
                            .adb
                            .active
                            .iter()
                            .find(|(s, _)| s == &d.serial)
                            .map(|(_, p)| *p);
                        ui.horizontal(|ui| {
                            let col = if active_port.is_some() {
                                p.ok
                            } else if d.ready() {
                                p.dim
                            } else {
                                p.warn
                            };
                            let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                            ui.painter().circle_filled(dot.center(), 4.5, col);
                            ui.label(RichText::new(d.label()).strong());
                            if !d.ready() {
                                ui.label(
                                    RichText::new(match d.state.as_str() {
                                        "unauthorized" => "tap \"Allow\" on the phone, then Refresh",
                                        "offline" => "offline — replug the cable",
                                        other => other,
                                    })
                                    .color(p.warn),
                                );
                                return;
                            }
                            let busy = app.intercept.adb.busy.is_some();
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if let Some(ap) = active_port {
                                    if ui.add_enabled(!busy, egui::Button::new("Stop intercepting")).clicked() {
                                        let (adb_path, serial) = (adb_path.clone(), d.serial.clone());
                                        app.intercept.adb.busy = Some("Resetting the phone…".into());
                                        adb_job(app, move || {
                                            let r = adb::deactivate(&adb_path, &serial, ap);
                                            AdbEvent::Deactivated(serial, r)
                                        });
                                    }
                                } else if ui
                                    .add_enabled(!busy, egui::Button::new(RichText::new("Intercept this phone").color(Color32::WHITE).strong()).fill(p.blue))
                                    .clicked()
                                {
                                    let ca = {
                                        let g = app.sh.ca.read().unwrap();
                                        g.as_ref().ok().map(|c| adb::CaInfo::from_pem(&c.cert_pem, &c.spki_fingerprint))
                                    };
                                    match ca {
                                        Some(Ok(ca)) => {
                                            let (adb_path, serial) = (adb_path.clone(), d.serial.clone());
                                            app.intercept.adb.busy = Some(format!("Setting up {}…", d.label()));
                                            app.intercept.adb.error = None;
                                            adb_job(app, move || {
                                                let r = adb::activate(&adb_path, &serial, port, &ca);
                                                AdbEvent::Activated(serial, port, r)
                                            });
                                        }
                                        Some(Err(e)) => app.toast(e),
                                        None => app.toast("No certificate available — check Settings"),
                                    }
                                }
                            });
                        });
                    }

                    // Result of the last activation, with CA steps when needed.
                    if let Some((serial, act)) = app.intercept.adb.last.clone() {
                        ui.add_space(6.0);
                        for n in &act.notes {
                            ui.label(RichText::new(n).size(12.0).color(p.ok));
                        }
                        match &act.trust {
                            adb::CaTrust::System => {
                                ui.label(RichText::new("All apps on the phone trust ReqScope until it reboots.").size(12.0).color(p.dim));
                            }
                            adb::CaTrust::UserInstallNeeded { device_path } => {
                                ui.add_space(4.0);
                                ui.label(RichText::new("One more step for HTTPS (phone isn't rooted):").strong().color(p.warn));
                                let name = device_path.rsplit('/').next().unwrap_or(device_path);
                                step(ui, p, 1, "On the phone open Settings > Security and privacy > More security settings > Install from device storage > CA certificate (on Pixel: Security > More > Encryption & credentials > Install a certificate).");
                                step(ui, p, 2, &format!("Pick {name} from the Download folder and confirm."));
                                step(ui, p, 3, "Chrome and Samsung Internet then show HTTPS here. Most other apps ignore user CAs by design (Android 7+), so their HTTPS shows as a TLS error.");
                                ui.horizontal(|ui| {
                                    if ui.button("Open security settings on the phone").clicked() {
                                        let adb_path = adb_path.clone();
                                        let serial = serial.clone();
                                        adb_job(app, move || match adb::open_cert_settings(&adb_path, &serial) {
                                            Ok(()) => AdbEvent::Note("Opened settings on the phone".into()),
                                            Err(e) => AdbEvent::Note(format!("Couldn't open settings: {e}")),
                                        });
                                    }
                                });
                            }
                        }
                    }
                    if !app.intercept.adb.active.is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("ReqScope turns the phone's proxy off again when you press Stop or close ReqScope. If it ever crashes, the next start cleans up.")
                                .size(11.5)
                                .color(p.dim),
                        );
                    }
                }
            }
        });
}

/// Reset every phone we pointed at ReqScope. Called when the app closes.
pub fn adb_shutdown(app: &mut App) {
    let active = std::mem::take(&mut app.intercept.adb.active);
    if active.is_empty() {
        return;
    }
    if let Some(adb_path) = app.intercept.adb.path.clone().flatten().or_else(adb::find_adb) {
        for (serial, port) in &active {
            let _ = adb::deactivate(&adb_path, serial, *port);
        }
    }
    adb::save_active(&app.sh.data_dir, &[]);
}

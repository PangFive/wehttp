//! "Settings" page.

use egui::{Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};

use super::{accent_button, bold_text, card, section_title, Pal};
use crate::launch;
use crate::model::export_dir;
use crate::App;

pub struct SettingsState {
    port_text: String,
}

impl SettingsState {
    pub fn new(port: u16) -> Self {
        SettingsState {
            port_text: port.to_string(),
        }
    }
}

pub fn show(app: &mut App, ctx: &egui::Context, p: &Pal) {
    let status = app.sh.status.lock().unwrap().clone();
    let mut s = app.sh.settings.read().unwrap().clone();
    let before = format!("{s:?}");
    let mut restart = false;

    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.bg).inner_margin(Margin::symmetric(36, 32)))
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let full_w = ui.available_width();
                let col_w = full_w.min(820.0);
                let pad = ((full_w - col_w) * 0.5).max(0.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if pad > 0.0 {
                        ui.add_space(pad);
                    }
                    ui.allocate_ui_with_layout(
                        Vec2::new(col_w, ui.available_height()),
                        Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(bold_text("Settings", 36.0, p.text));
                ui.add_space(22.0);

                card(ui, p, |ui| {
                    section_title(ui, p, "Proxy");
                    ui.add_space(6.0);
                    match (status.port, &status.error) {
                        (Some(port), _) => ui.label(
                            RichText::new(format!(
                                "Running on {}:{port}",
                                if s.listen_all { "0.0.0.0" } else { "127.0.0.1" }
                            ))
                            .color(p.ok)
                            .strong(),
                        ),
                        (None, Some(e)) => ui.label(RichText::new(e).color(p.bad)),
                        _ => ui.label(RichText::new("Starting…").color(p.dim)),
                    };
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Preferred port");
                        ui.add(egui::TextEdit::singleline(&mut app.settings.port_text).desired_width(70.0));
                        if ui.button("Apply").clicked() {
                            match app.settings.port_text.trim().parse::<u16>() {
                                Ok(port) if port >= 1 => {
                                    s.port = port;
                                    restart = true;
                                }
                                _ => app.toast("Ports are whole numbers from 1 to 65535"),
                            }
                        }
                        ui.label(
                            RichText::new("If it's busy, the next free one is used.")
                                .small()
                                .color(p.dim),
                        );
                    });
                    if ui
                        .checkbox(
                            &mut s.listen_all,
                            "Let other devices on my network connect (phones, containers, VMs)",
                        )
                        .changed()
                    {
                        restart = true;
                    }
                });
                ui.add_space(12.0);

                card(ui, p, |ui| {
                    section_title(ui, p, "Certificate");
                    ui.add_space(6.0);
                    let ca_info = {
                        let g = app.sh.ca.read().unwrap();
                        match &*g {
                            Ok(ca) => Ok((
                                ca.cert_path.clone(),
                                ca.fingerprint.clone(),
                                ca.spki_fingerprint.clone(),
                                ca.cert_pem.clone(),
                                ca.is_custom,
                                ca.not_after,
                            )),
                            Err(e) => Err(e.clone()),
                        }
                    };
                    match ca_info {
                        Ok((cert, fp, spki, pem, is_custom, not_after)) => {
                            ui.label(if is_custom {
                                "Using your existing custom CA certificate for HTTPS interception."
                            } else {
                                "HTTPS traffic is read using a certificate made on this computer just for you. Nothing leaves your machine."
                            });
                            ui.add_space(4.0);
                            egui::Grid::new("ca").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                                ui.label(RichText::new("File").color(p.dim));
                                ui.add(egui::Label::new(RichText::new(cert.display().to_string()).monospace()).wrap());
                                ui.end_row();
                                ui.label(RichText::new("SHA-256").color(p.dim));
                                ui.add(egui::Label::new(RichText::new(&fp).monospace().small()).wrap());
                                ui.end_row();
                                ui.label(RichText::new("SPKI Pin").color(p.dim));
                                ui.add(egui::Label::new(RichText::new(&spki).monospace().small()).wrap());
                                ui.end_row();
                                ui.label(RichText::new("Expires").color(p.dim));
                                let days_left = (not_after - crate::model::now_unix_ms() as i64 / 1000) / 86_400;
                                let expiry = format!(
                                    "{} ({days_left} days left)",
                                    crate::certs::format_unix_date(not_after)
                                );
                                ui.label(if days_left < 30 {
                                    RichText::new(expiry).color(p.bad)
                                } else {
                                    RichText::new(expiry)
                                });
                                ui.end_row();
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Save a copy").clicked() {
                                    let dest = export_dir().join("reqscope-ca.pem");
                                    match std::fs::copy(&cert, &dest) {
                                        Ok(_) => app.toast(format!("Saved to {}", dest.display())),
                                        Err(e) => app.toast(format!("Couldn't save: {e}")),
                                    }
                                }
                                if ui.button("Copy as text").clicked() {
                                    ctx.copy_text(pem);
                                    app.toast("Certificate copied");
                                }
                                if ui.button("Open its folder").clicked() {
                                    if let Some(d) = cert.parent() {
                                        launch::open_folder(d);
                                    }
                                }
                                #[cfg(windows)]
                                if ui
                                    .button("Trust it on this PC")
                                    .on_hover_text("Windows will ask you to confirm. Lets Firefox and other apps read HTTPS through ReqScope.")
                                    .clicked()
                                {
                                    let sh = app.sh.clone();
                                    let cert2 = cert.clone();
                                    std::thread::spawn(move || match launch::trust_certificate(&cert2) {
                                        Ok(m) | Err(m) => sh.notice(m),
                                    });
                                }
                            });
                        }
                        Err(e) => {
                            ui.label(RichText::new(format!("The certificate couldn't be created: {e}")).color(p.bad));
                            ui.label("Plain HTTP still works, but HTTPS can't be read.");
                        }
                    }

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(RichText::new("Custom CA (RSA or P-256 PEM)").strong());
                    ui.add_space(4.0);
                    let mut reload_ca = false;
                    ui.horizontal_wrapped(|ui| {
                        if let Some((htk_cert, htk_key)) = crate::certs::find_existing_httptoolkit_ca() {
                            if accent_button(ui, p, "Use installed HTTP Toolkit CA").clicked() {
                                s.ca_cert_path = htk_cert.display().to_string();
                                s.ca_key_path = htk_key.display().to_string();
                                reload_ca = true;
                            }
                        }
                        if !s.ca_cert_path.is_empty() || !s.ca_key_path.is_empty() {
                            if ui.button("Reset to ReqScope CA").clicked() {
                                s.ca_cert_path.clear();
                                s.ca_key_path.clear();
                                reload_ca = true;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    egui::Grid::new("custom-ca").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                        ui.label(RichText::new("CA cert (.pem)").color(p.dim));
                        ui.add(egui::TextEdit::singleline(&mut s.ca_cert_path).desired_width(480.0));
                        ui.end_row();
                        ui.label(RichText::new("CA key (.key)").color(p.dim));
                        ui.add(egui::TextEdit::singleline(&mut s.ca_key_path).desired_width(480.0));
                        ui.end_row();
                    });
                    ui.add_space(4.0);
                    if ui.button("Apply CA paths").clicked() {
                        reload_ca = true;
                    }
                    if reload_ca {
                        *app.sh.settings.write().unwrap() = s.clone();
                        app.sh.save_settings();
                        match app.sh.reload_ca() {
                            Ok(_) => app.toast("Active CA reloaded"),
                            Err(e) => app.toast(format!("Failed to load CA: {e}")),
                        }
                    }
                });
                ui.add_space(12.0);

                card(ui, p, |ui| {
                    section_title(ui, p, "Connecting to servers");
                    ui.add_space(6.0);
                    ui.checkbox(
                        &mut s.ignore_upstream_tls,
                        "Accept servers with broken or self-signed HTTPS certificates",
                    );
                    ui.label(
                        RichText::new("Handy for local test servers. Leave it off for anything real.")
                            .small()
                            .color(p.dim),
                    );
                    ui.add_space(10.0);
                    ui.label(RichText::new("Upstream proxy").strong());
                    ui.label(
                        RichText::new("Send everything on through another HTTP proxy, e.g. your office proxy. Leave empty to connect directly.")
                            .small()
                            .color(p.dim),
                    );
                    ui.add_space(4.0);
                    egui::Grid::new("upstream-proxy").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                        ui.label(RichText::new("Address").color(p.dim));
                        ui.add(
                            egui::TextEdit::singleline(&mut s.upstream_proxy)
                                .hint_text("http://user:pass@proxy.example:3128")
                                .desired_width(420.0),
                        );
                        ui.end_row();
                        ui.label(RichText::new("Skip for").color(p.dim));
                        ui.add(
                            egui::TextEdit::singleline(&mut s.upstream_bypass)
                                .hint_text("localhost, *.corp, .local")
                                .desired_width(420.0),
                        );
                        ui.end_row();
                    });
                    match crate::proxy::parse_upstream_proxy(&s.upstream_proxy) {
                        Ok(Some(up)) => ui.label(
                            RichText::new(format!(
                                "Forwarding through {}:{}{}",
                                up.host,
                                up.port,
                                if up.auth.is_some() { " with login" } else { "" }
                            ))
                            .small()
                            .color(p.ok),
                        ),
                        Ok(None) => ui.label(RichText::new("Connecting directly").small().color(p.dim)),
                        Err(e) => ui.label(RichText::new(e).small().color(p.bad)),
                    };
                });
                ui.add_space(12.0);

                card(ui, p, |ui| {
                    section_title(ui, p, "Theme");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        if theme_swatch_card(
                            ui,
                            p,
                            "Dark",
                            s.dark,
                            [
                                Color32::from_rgb(0x1E, 0x20, 0x28),
                                Color32::from_rgb(0x32, 0x34, 0x3B),
                                Color32::from_rgb(0x2D, 0x4C, 0xBD),
                                Color32::from_rgb(0xE1, 0x42, 0x1F),
                            ],
                        ) {
                            s.dark = true;
                        }
                        if theme_swatch_card(
                            ui,
                            p,
                            "Light",
                            !s.dark,
                            [
                                Color32::from_rgb(0xE4, 0xE8, 0xED),
                                Color32::from_rgb(0xFA, 0xFA, 0xFA),
                                Color32::from_rgb(0x2D, 0x4C, 0xBD),
                                Color32::from_rgb(0xE1, 0x42, 0x1F),
                            ],
                        ) {
                            s.dark = false;
                        }
                    });
                });
                ui.add_space(12.0);

                card(ui, p, |ui| {
                    section_title(ui, p, "Your data");
                    ui.add_space(6.0);
                    ui.label(format!("Rules, settings and the certificate live in {}", app.sh.data_dir.display()));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Open that folder").clicked() {
                            launch::open_folder(&app.sh.data_dir);
                        }
                        if accent_button(ui, p, "Clear captured traffic").clicked() {
                            app.sh.exchanges.lock().unwrap().clear();
                            app.view.selected = None;
                            app.toast("Traffic cleared");
                        }
                    });
                });
                        },
                    );
                });
            });
        });

    if format!("{s:?}") != before {
        let (port, all) = (s.port, s.listen_all);
        *app.sh.settings.write().unwrap() = s;
        app.sh.save_settings();
        if restart {
            let _ = app.port_tx.send((port, all));
        }
    }
}

fn theme_swatch_card(
    ui: &mut egui::Ui,
    p: &Pal,
    label: &str,
    selected: bool,
    swatches: [Color32; 4],
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(152.0, 62.0), Sense::click());
    let stroke = if selected {
        Stroke::new(2.0_f32, p.accent)
    } else if resp.hovered() {
        Stroke::new(1.5_f32, p.blue_hover)
    } else {
        Stroke::new(1.0_f32, p.border_strong)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(4),
        p.card_alt,
        stroke,
        StrokeKind::Inside,
    );
    // 2x2 palette preview block matching httptoolkit-ui ThemeColors
    let sw = Rect::from_min_size(Pos2::new(rect.min.x + 10.0, rect.min.y + 11.0), Vec2::splat(40.0));
    let half = 20.0;
    let pts = [
        Pos2::new(sw.min.x, sw.min.y),
        Pos2::new(sw.min.x + half, sw.min.y),
        Pos2::new(sw.min.x, sw.min.y + half),
        Pos2::new(sw.min.x + half, sw.min.y + half),
    ];
    for (pt, col) in pts.into_iter().zip(swatches) {
        ui.painter()
            .rect_filled(Rect::from_min_size(pt, Vec2::splat(half)), 0, col);
    }
    ui.painter()
        .rect_stroke(sw, CornerRadius::same(2), Stroke::new(1.0_f32, p.border_strong), StrokeKind::Outside);
    ui.painter().text(
        Pos2::new(sw.max.x + 14.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        super::bold_font(14.5),
        p.text,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adb;
mod certs;
mod launch;
mod model;
mod proxy;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use model::{Shared, State};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Intercept,
    View,
    Mock,
    Send,
    Settings,
}

pub struct App {
    pub sh: Arc<Shared>,
    pub rt: tokio::runtime::Runtime,
    pub port_tx: tokio::sync::watch::Sender<(u16, bool)>,
    pub page: Page,
    pub view: ui::view::ViewState,
    pub mock: ui::mock::MockState,
    pub send: ui::send::SendState,
    pub settings: ui::settings::SettingsState,
    pub intercept: ui::intercept::InterceptState,
    pub toast: Option<(String, Instant)>,
    pub paused_count: usize,
    pub total_count: usize,
    applied_dark: Option<bool>,
    shot: Option<PathBuf>,
    frames: u32,
    shot_asked: bool,
}

impl App {
    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn screenshot_step(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else {
            return;
        };
        ctx.request_repaint();
        self.frames += 1;
        if self.frames >= 120 && !self.shot_asked {
            self.shot_asked = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        let image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = image {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let [w, h] = img.size;
            let res = image::save_buffer(
                &path,
                img.as_raw(),
                w as u32,
                h as u32,
                image::ExtendedColorType::Rgba8,
            );
            match res {
                Ok(_) => std::process::exit(0),
                Err(e) => {
                    eprintln!("could not save screenshot: {e}");
                    std::process::exit(1);
                }
            }
        }
        if self.frames > 900 {
            eprintln!("screenshot never arrived");
            std::process::exit(1);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dark = self.sh.settings.read().unwrap().dark;
        let pal = ui::Pal::new(dark);
        if self.applied_dark != Some(dark) {
            ui::apply_style(ctx, &pal);
            self.applied_dark = Some(dark);
        }

        // Messages from background work.
        let notices: Vec<String> = std::mem::take(&mut *self.sh.notices.lock().unwrap());
        if let Some(last) = notices.into_iter().last() {
            self.toast(last);
        }

        {
            let xs = self.sh.exchanges.lock().unwrap();
            self.total_count = xs.len();
            let paused: Vec<u64> = xs
                .iter()
                .filter(|x| x.state == State::Paused)
                .map(|x| x.id)
                .collect();
            drop(xs);
            if paused.len() > self.paused_count {
                // Something new is waiting for you: jump to it.
                if let Some(id) = paused.last() {
                    self.view.selected = Some(*id);
                    self.page = Page::View;
                }
            }
            self.paused_count = paused.len();
        }

        ui::menu_bar(self, ctx, &pal);
        ui::sidebar(self, ctx, &pal);
        match self.page {
            Page::Intercept => ui::intercept::show(self, ctx, &pal),
            Page::View => ui::view::show(self, ctx, &pal),
            Page::Mock => ui::mock::show(self, ctx, &pal),
            Page::Send => ui::send::show(self, ctx, &pal),
            Page::Settings => ui::settings::show(self, ctx, &pal),
        }

        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(5) {
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -18.0])
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(pal.sidebar)
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_max_width(420.0);
                                ui.label(
                                    egui::RichText::new(msg.as_str()).color(egui::Color32::WHITE),
                                );
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(250));
            } else {
                self.toast = None;
            }
        }

        self.screenshot_step(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Phones pointed at us would lose internet once our tunnel is gone.
        ui::intercept::adb_shutdown(self);
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let initial_page = args
        .iter()
        .position(|a| a == "--page")
        .and_then(|i| args.get(i + 1))
        .map(|p| match p.to_ascii_lowercase().as_str() {
            "view" => Page::View,
            "modify" | "mock" => Page::Mock,
            "send" => Page::Send,
            "settings" => Page::Settings,
            _ => Page::Intercept,
        })
        .unwrap_or(Page::Intercept);

    let initial_modal = args
        .iter()
        .position(|a| a == "--modal")
        .and_then(|i| args.get(i + 1))
        .and_then(|m| match m.to_ascii_lowercase().as_str() {
            "android" => Some(ui::intercept::Opt::Android),
            _ => None,
        });

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(4)
        .build()
        .expect("tokio runtime");
    let sh = Arc::new(Shared::new());
    let s = sh.settings.read().unwrap().clone();
    let (port_tx, port_rx) = tokio::sync::watch::channel((s.port, s.listen_all));
    rt.spawn(proxy::run(sh.clone(), port_rx));

    if args.iter().any(|a| a == "--headless") {
        // Proxy only, no window (for scripted testing). Prints what it captures.
        let _keep = (&rt, &port_tx);
        let mut printed = std::collections::HashSet::<u64>::new();
        let mut announced = false;
        match &*sh.ca.read().unwrap() {
            Ok(ca) => println!("certificate ready: {} (spki: {})", ca.cert_path.display(), ca.spki_fingerprint),
            Err(e) => println!("certificate error: {e}"),
        }
        loop {
            std::thread::sleep(Duration::from_millis(200));
            if !announced {
                if let Some(p) = sh.proxy_port() {
                    println!("proxy listening on 127.0.0.1:{p}");
                    announced = true;
                }
            }
            for x in sh.exchanges.lock().unwrap().iter() {
                if x.state != State::Pending && x.state != State::Paused && printed.insert(x.id) {
                    let status = x.resp.as_ref().map(|r| r.status.to_string()).unwrap_or_else(|| format!("{:?}", x.state));
                    println!("{} {} -> {} ({} bytes)", x.req.method, x.req.url(), status, x.resp.as_ref().map(|r| r.body.len()).unwrap_or(0));
                }
            }
            use std::io::Write;
            let _ = std::io::stdout().flush();
        }
    }

    let mut vp = egui::ViewportBuilder::default()
        .with_title(model::APP_NAME)
        .with_inner_size([1320.0, 840.0])
        .with_min_inner_size([960.0, 600.0]);
    if shot.is_some() {
        vp = vp.with_active(false);
        #[cfg(windows)]
        {
            vp = vp.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if shot.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }

    eframe::run_native(
        model::APP_NAME,
        options,
        Box::new(move |cc| {
            sh.set_ctx(cc.egui_ctx.clone());
            ui::install_fonts(&cc.egui_ctx);
            if shot.is_none() {
                // A previous run that crashed may have left a phone pointing at a dead tunnel.
                let sh2 = sh.clone();
                std::thread::spawn(move || {
                    let fixed = adb::cleanup_stale(&sh2.data_dir);
                    if !fixed.is_empty() {
                        sh2.notice(format!(
                            "Reset the proxy on {} phone(s) left connected by an earlier ReqScope session",
                            fixed.len()
                        ));
                    }
                });
            }
            let rules = sh.rules.read().unwrap().clone();
            let port = s.port;
    let mut intercept = ui::intercept::InterceptState::default();
            intercept.modal = initial_modal;
            Ok(Box::new(App {
                sh,
                rt,
                port_tx,
                page: initial_page,
                view: Default::default(),
                mock: ui::mock::MockState::new(rules),
                send: Default::default(),
                settings: ui::settings::SettingsState::new(port),
                intercept,
                toast: None,
                paused_count: 0,
                total_count: 0,
                applied_dark: None,
                shot,
                frames: 0,
                shot_asked: false,
            }))
        }),
    )
}

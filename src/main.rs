#![windows_subsystem = "windows"]
mod engine;
mod login;

use eframe::egui::{self, Color32, Rounding, Stroke};
use engine::*;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const RED: Color32 = Color32::from_rgb(254, 44, 85);

struct App {
    p: Project,
    scene: usize,
    selected: usize,
    server: String,
    key: String,
    child: Option<std::process::Child>,
    started: Instant,
    status: String,
    video: Vec<String>,
    audio: Vec<String>,
    clipboard: Option<arboard::Clipboard>,
    watch: bool,
    checked: Instant,
}

impl App {
    fn new() -> Self {
        let p: Project = std::fs::read_to_string("studio.json").ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .filter(|p: &Project| !p.scenes.is_empty())
            .unwrap_or_default();
        let (video, audio) = devices();
        Self { p, scene: 0, selected: 0, server: String::new(), key: String::new(), child: None,
            started: Instant::now(), status: "Ready".into(), video, audio,
            clipboard: arboard::Clipboard::new().ok(), watch: false, checked: Instant::now() }
    }

    fn go(&mut self, output: String) {
        match start(&self.p, self.scene, &output) {
            Ok(c) => { self.child = Some(c); self.started = Instant::now(); self.status = "Encoder running".into(); }
            Err(e) => self.status = e,
        }
    }

    // Picks up the values when the user presses Copy on TikTok's page
    fn read_clipboard(&mut self) {
        if !self.watch || self.checked.elapsed() < Duration::from_millis(500) { return; }
        self.checked = Instant::now();
        let Some(text) = self.clipboard.as_mut().and_then(|c| c.get_text().ok()) else { return };
        let t = text.trim();
        if t.starts_with("rtmp") { self.server = t.into(); self.status = "Server URL received".into(); }
        else if t.starts_with("stream-") || t.contains("expire=") { self.key = t.into(); self.status = "Key received".into(); }
        if !self.server.is_empty() && !self.key.is_empty() { self.watch = false; self.status = "Ready to Go LIVE".into(); }
    }
}

fn device_box(ui: &mut egui::Ui, label: &str, value: &mut String, list: &[String]) {
    egui::ComboBox::from_label(label).width(150.0)
        .selected_text(if value.is_empty() { "None" } else { value.as_str() })
        .show_ui(ui, |ui| {
            ui.selectable_value(value, String::new(), "None");
            for d in list { ui.selectable_value(value, d.clone(), d); }
        });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        ctx.set_visuals(egui::Visuals::dark());
        self.read_clipboard();
        if let Some(c) = self.child.as_mut() {
            if let Ok(Some(code)) = c.try_wait() {
                self.child = None;
                self.status = format!("Encoder stopped ({code}). See ffmpeg.log");
            }
        }
        let live = self.child.is_some();

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("TikStream").color(RED));
                ui.add_enabled_ui(!live, |ui| {
                    ui.selectable_value(&mut self.p.portrait, true, "Portrait");
                    ui.selectable_value(&mut self.p.portrait, false, "Landscape");
                });
                if ui.button("Save").clicked() {
                    let json = serde_json::to_string_pretty(&self.p).unwrap_or_default();
                    self.status = match std::fs::write("studio.json", json) { Ok(()) => "Saved".into(), Err(e) => e.to_string() };
                }
                ui.label(&self.status);
                if live {
                    let s = self.started.elapsed().as_secs();
                    ui.colored_label(RED, format!("ON AIR {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60));
                }
            });
        });

        // Left: scenes and sources, as in LIVE Studio
        egui::SidePanel::left("left").default_width(250.0).show(ctx, |ui| {
            ui.add_enabled_ui(!live, |ui| {
                ui.strong("Scenes");
                for (i, s) in self.p.scenes.iter().enumerate() {
                    if ui.selectable_label(i == self.scene, &s.name).clicked() { self.scene = i; self.selected = 0; }
                }
                if ui.button("+ Scene").clicked() {
                    let name = format!("Scene {}", self.p.scenes.len() + 1);
                    self.p.scenes.push(Scene { name, sources: vec![] });
                }
                ui.separator();
                ui.strong("Sources");
                let sources = &mut self.p.scenes[self.scene].sources;
                ui.horizontal_wrapped(|ui| {
                    for kind in [Kind::Screen, Kind::Window, Kind::Camera, Kind::Image, Kind::Text] {
                        if ui.button(format!("+ {kind:?}")).clicked() {
                            sources.push(Source { kind, value: String::new(), visible: true, rect: [0.1, 0.1, 0.5, 0.2] });
                            self.selected = sources.len() - 1;
                        }
                    }
                });
                for (i, s) in sources.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut s.visible, "");
                        if ui.selectable_label(i == self.selected, format!("{:?} {}", s.kind, s.value)).clicked() { self.selected = i; }
                    });
                }
                if let Some(s) = sources.get_mut(self.selected) {
                    ui.separator();
                    match s.kind {
                        Kind::Camera => device_box(ui, "Camera", &mut s.value, &self.video),
                        Kind::Screen => {}
                        _ => { ui.label("Window title / image path / text"); ui.text_edit_singleline(&mut s.value); }
                    }
                    ui.add(egui::Slider::new(&mut s.rect[2], 0.05..=1.0).text("Width"));
                    ui.add(egui::Slider::new(&mut s.rect[3], 0.05..=1.0).text("Height"));
                    if ui.button("Remove source").clicked() { sources.remove(self.selected); self.selected = 0; }
                }
            });
        });

        // Right: account and LIVE settings
        egui::SidePanel::right("right").default_width(250.0).show(ctx, |ui| {
            ui.strong("TikTok account");
            if ui.button("Sign in / set up LIVE").clicked() {
                let spawned = std::env::current_exe().and_then(|e| std::process::Command::new(e).arg("--login").spawn());
                match spawned {
                    Ok(_) => { self.watch = true; self.server.clear(); self.key.clear();
                        self.status = "On TikTok's page: press Copy for URL, then key".into(); }
                    Err(e) => self.status = e.to_string(),
                }
            }
            ui.label("Server URL");
            ui.text_edit_singleline(&mut self.server);
            ui.label("Key");
            ui.add(egui::TextEdit::singleline(&mut self.key).password(true));
            ui.separator();
            ui.add_enabled_ui(!live, |ui| {
                egui::ComboBox::from_label("Encoder").selected_text(self.p.encoder.clone()).show_ui(ui, |ui| {
                    for e in ["libx264", "h264_nvenc", "h264_amf", "h264_qsv"] {
                        ui.selectable_value(&mut self.p.encoder, e.to_string(), e);
                    }
                });
                ui.add(egui::Slider::new(&mut self.p.bitrate, 1500..=8000).text("kbps"));
                ui.add(egui::Slider::new(&mut self.p.fps, 24..=60).text("FPS"));
                ui.separator();
                ui.strong("Audio mixer");
                device_box(ui, "Mic", &mut self.p.mic, &self.audio);
                ui.add(egui::Slider::new(&mut self.p.mic_vol, 0.0..=2.0));
                device_box(ui, "Desktop", &mut self.p.desktop_audio, &self.audio);
                ui.add(egui::Slider::new(&mut self.p.desktop_vol, 0.0..=2.0));
                if ui.button("Refresh devices").clicked() { (self.video, self.audio) = devices(); }
            });
            ui.separator();
            if live {
                if ui.button("Stop").clicked() {
                    if let Some(c) = self.child.take() { stop(c); }
                    self.status = "Stopped. End the LIVE on TikTok's page too".into();
                }
            } else {
                let ready = self.server.starts_with("rtmp") && !self.key.is_empty();
                if ui.add_enabled(ready, egui::Button::new("Go LIVE").fill(RED)).clicked() {
                    self.go(format!("{}/{}", self.server.trim_end_matches('/'), self.key));
                }
                if ui.button("Record test").clicked() {
                    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    self.go(format!("record_{t}.mp4"));
                }
            }
        });

        // Center: layout canvas (drag to move)
        egui::CentralPanel::default().show(ctx, |ui| {
            let (w, h) = self.p.size();
            let a = ui.available_size();
            let k = (a.x / w as f32).min(a.y / h as f32);
            let (area, _) = ui.allocate_exact_size(egui::vec2(w as f32 * k, h as f32 * k), egui::Sense::hover());
            ui.painter().rect_filled(area, Rounding::same(6.0), Color32::BLACK);
            for (i, s) in self.p.scenes[self.scene].sources.iter_mut().enumerate() {
                if !s.visible { continue; }
                let r = egui::Rect::from_min_size(
                    area.min + egui::vec2(s.rect[0] * area.width(), s.rect[1] * area.height()),
                    egui::vec2(s.rect[2] * area.width(), s.rect[3] * area.height()));
                let resp = ui.interact(r, ui.id().with(i), egui::Sense::click_and_drag());
                if !live && (resp.dragged() || resp.clicked()) {
                    self.selected = i;
                    let d = resp.drag_delta();
                    s.rect[0] = (s.rect[0] + d.x / area.width()).clamp(0.0, 1.0);
                    s.rect[1] = (s.rect[1] + d.y / area.height()).clamp(0.0, 1.0);
                }
                let color = if i == self.selected { RED } else { Color32::GRAY };
                ui.painter().rect_stroke(r, Rounding::same(3.0), Stroke::new(2.0, color));
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, format!("{:?}", s.kind),
                    egui::FontId::proportional(14.0), Color32::WHITE);
            }
        });
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(c) = self.child.take() { stop(c); }
    }
}

fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--login") {
        login::run();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native("TikStream", options, Box::new(|_| Ok(Box::new(App::new()))))
}

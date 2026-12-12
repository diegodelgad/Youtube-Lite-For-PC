#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

use eframe::egui;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const MAX_THUMBS: usize = 60;

#[derive(Clone)]
struct Video {
    id: String,
    title: String,
    channel: String,
    duration: String,
    views: String,
}

enum Msg {
    Results(Result<Vec<Video>, String>),
    Thumb(String, Option<egui::ColorImage>),
    Status(String),
}

struct App {
    query: String,
    videos: Vec<Video>,
    status: String,
    searching: bool,
    quality: usize,
    audio_only: bool,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    order: Vec<String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

const QUALITIES: [(&str, &str); 5] = [
    ("360p", "360"),
    ("480p", "480"),
    ("720p", "720"),
    ("1080p", "1080"),
    ("Mejor", "4320"),
];

fn hide(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Busca el ejecutable junto al .exe primero, luego en el PATH.
fn tool(name: &str) -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for ext in ["exe", ""] {
                let p = if ext.is_empty() { dir.join(name) } else { dir.join(format!("{name}.{ext}")) };
                if p.exists() {
                    return p.to_string_lossy().into_owned();
                }
            }
        }
    }
    name.to_string()
}

fn fmt_dur(s: f64) -> String {
    let s = s as u64;
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m}:{sec:02}") }
}

fn fmt_views(v: f64) -> String {
    if v >= 1e9 { format!("{:.1} mil M vistas", v / 1e9) }
    else if v >= 1e6 { format!("{:.1} M vistas", v / 1e6) }
    else if v >= 1e3 { format!("{:.0} K vistas", v / 1e3) }
    else { format!("{v:.0} vistas") }
}

fn text_of(v: &serde_json::Value) -> String {
    v["simpleText"].as_str().map(String::from)
        .or_else(|| v["runs"][0]["text"].as_str().map(String::from))
        .unwrap_or_default()
}

fn collect_videos(v: &serde_json::Value, out: &mut Vec<Video>) {
    match v {
        serde_json::Value::Object(m) => {
            if let Some(r) = m.get("videoRenderer") {
                if let Some(id) = r["videoId"].as_str() {
                    out.push(Video {
                        id: id.to_string(),
                        title: text_of(&r["title"]),
                        channel: text_of(&r["ownerText"]),
                        duration: text_of(&r["lengthText"]),
                        views: text_of(&r["viewCountText"]),
                    });
                }
                return;
            }
            for x in m.values() { collect_videos(x, out); }
        }
        serde_json::Value::Array(a) => for x in a { collect_videos(x, out); },
        _ => {}
    }
}

/// Búsqueda directa a la API interna de YouTube: ~1 s, sin lanzar yt-dlp.
fn search_fast(query: &str) -> Result<Vec<Video>, String> {
    let body = serde_json::json!({
        "context": {"client": {"clientName": "WEB", "clientVersion": "2.20241201.00.00", "hl": "es", "gl": "MX"}},
        "query": query,
        "params": "EgIQAQ=="
    });
    let resp = ureq::post("https://www.youtube.com/youtubei/v1/search?prettyPrint=false")
        .timeout(std::time::Duration::from_secs(10))
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/120 Safari/537.36")
        .send_json(body)
        .map_err(|e| e.to_string())?;
    let j: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
    let mut v = Vec::new();
    collect_videos(&j, &mut v);
    if v.is_empty() { Err("sin resultados".into()) } else { Ok(v) }
}

fn search(query: &str) -> Result<Vec<Video>, String> {
    search_fast(query).or_else(|_| search_ytdlp(query))
}

fn search_ytdlp(query: &str) -> Result<Vec<Video>, String> {
    let out = hide(
        Command::new(tool("yt-dlp"))
            .args(["--flat-playlist", "-J", "--no-warnings", "--no-playlist"])
            .arg(format!("ytsearch24:{query}"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
    .output()
    .map_err(|e| format!("No pude ejecutar yt-dlp ({e}). Ponlo junto al .exe o en el PATH."))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("error de yt-dlp").to_string());
    }
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let mut v = Vec::new();
    for e in j["entries"].as_array().unwrap_or(&vec![]) {
        let Some(id) = e["id"].as_str() else { continue };
        v.push(Video {
            id: id.to_string(),
            title: e["title"].as_str().unwrap_or("(sin título)").to_string(),
            channel: e["channel"].as_str().or(e["uploader"].as_str()).unwrap_or("").to_string(),
            duration: e["duration"].as_f64().map(fmt_dur).unwrap_or_default(),
            views: e["view_count"].as_f64().map(fmt_views).unwrap_or_default(),
        });
    }
    Ok(v)
}

fn fetch_thumb(id: &str) -> Option<egui::ColorImage> {
    let url = format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg");
    let resp = ureq::get(&url).call().ok()?;
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut buf).ok()?;
    let img = image::load_from_memory(&buf).ok()?.thumbnail(256, 144).to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

impl App {
    fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            query: String::new(),
            videos: vec![],
            status: "Escribe algo para buscar o pega un enlace de YouTube.".into(),
            searching: false,
            quality: 2,
            audio_only: false,
            thumbs: HashMap::new(),
            order: vec![],
            tx,
            rx,
        }
    }

    fn start_search(&mut self, ctx: &egui::Context) {
        let q = self.query.trim().to_string();
        if q.is_empty() { return; }
        if q.starts_with("http://") || q.starts_with("https://") {
            self.play(&q, ctx);
            return;
        }
        self.searching = true;
        self.status = "Buscando…".into();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Results(search(&q)));
            ctx.request_repaint();
        });
    }

    fn play(&mut self, url: &str, ctx: &egui::Context) {
        let h = QUALITIES[self.quality].1;
        let fmt = if self.audio_only {
            "bestaudio/best".to_string()
        } else {
            format!("bestvideo[height<=?{h}]+bestaudio/best[height<=?{h}]/best")
        };
        let mut cmd = Command::new(tool("mpv"));
        cmd.arg(format!("--ytdl-format={fmt}"))
            .args(["--hwdec=auto-safe", "--force-window=yes", "--cache=yes", "--demuxer-max-bytes=64MiB", "--demuxer-max-back-bytes=16MiB", "--osc=yes", "--keep-open=no"])
            .arg(format!("--script-opts=ytdl_hook-ytdl_path={}", tool("yt-dlp")))
            .args(["--msg-level=all=error,ytdl_hook=error"])
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if self.audio_only {
            cmd.arg("--no-video").arg("--force-window=no");
        }
        match hide(&mut cmd).spawn() {
            Ok(mut child) => {
                self.status = "Abriendo en mpv (puede tardar unos segundos)…".into();
                let (tx, ctx) = (self.tx.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let mut err = String::new();
                    if let Some(mut se) = child.stderr.take() {
                        let _ = std::io::Read::read_to_string(&mut se, &mut err);
                    }
                    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
                    let msg = if ok && err.trim().is_empty() {
                        "Listo.".to_string()
                    } else {
                        let tail: Vec<&str> = err.lines().rev().take(4).collect();
                        let tail: Vec<&str> = tail.into_iter().rev().collect();
                        let _ = std::fs::write("litetube-error.log", &err);
                        format!("mpv: {}", tail.join(" | "))
                    };
                    let _ = tx.send(Msg::Status(msg));
                    ctx.request_repaint();
                });
            }
            Err(e) => self.status = format!("No pude ejecutar mpv ({e}). Ponlo junto al .exe o en el PATH."),
        }
    }

    fn ensure_thumb(&mut self, id: &str, ctx: &egui::Context) {
        if self.thumbs.contains_key(id) { return; }
        self.thumbs.insert(id.to_string(), None);
        self.order.push(id.to_string());
        if self.order.len() > MAX_THUMBS {
            let old = self.order.remove(0);
            self.thumbs.remove(&old);
        }
        let (tx, ctx, id) = (self.tx.clone(), ctx.clone(), id.to_string());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Thumb(id.clone(), fetch_thumb(&id)));
            ctx.request_repaint();
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Results(r) => {
                    self.searching = false;
                    match r {
                        Ok(v) => {
                            self.status = format!("{} resultados", v.len());
                            self.videos = v;
                            self.thumbs.clear();
                            self.order.clear();
                        }
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                }
                Msg::Status(m) => self.status = m,
                Msg::Thumb(id, img) => {
                    if let (Some(img), true) = (img, self.thumbs.contains_key(&id)) {
                        let tex = ctx.load_texture(&id, img, egui::TextureOptions::LINEAR);
                        self.thumbs.insert(id, Some(tex));
                    }
                }
            }
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let r = ui.add_sized(
                    [ui.available_width() - 90.0, 28.0],
                    egui::TextEdit::singleline(&mut self.query).hint_text("Buscar en YouTube o pegar enlace…"),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add_enabled(!self.searching, egui::Button::new("Buscar")).clicked() || enter) && !self.searching {
                    self.start_search(ctx);
                }
            });
            ui.horizontal(|ui| {
                egui::ComboBox::from_label("Calidad")
                    .selected_text(QUALITIES[self.quality].0)
                    .show_ui(ui, |ui| {
                        for (i, (n, _)) in QUALITIES.iter().enumerate() {
                            ui.selectable_value(&mut self.quality, i, *n);
                        }
                    });
                ui.checkbox(&mut self.audio_only, "Solo audio");
                ui.label(&self.status);
            });
            ui.add_space(4.0);
        });

        let mut to_play: Option<String> = None;
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                let videos = self.videos.clone();
                for v in &videos {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 100.0), egui::Sense::click());
                    if !ui.is_rect_visible(rect) { continue; }
                    self.ensure_thumb(&v.id, ctx);
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, 6.0, ui.visuals().widgets.hovered.bg_fill);
                    }
                    let img_rect = egui::Rect::from_min_size(rect.min + egui::vec2(4.0, 4.0), egui::vec2(168.0, 94.0));
                    match self.thumbs.get(&v.id) {
                        Some(Some(t)) => { egui::Image::new(t).paint_at(ui, img_rect); }
                        _ => { ui.painter().rect_filled(img_rect, 4.0, egui::Color32::from_gray(40)); }
                    }
                    if !v.duration.is_empty() {
                        let p = img_rect.right_bottom() - egui::vec2(4.0, 4.0);
                        let g = ui.painter().layout_no_wrap(v.duration.clone(), egui::FontId::proportional(12.0), egui::Color32::WHITE);
                        let r = egui::Rect::from_min_size(p - g.size() - egui::vec2(4.0, 2.0), g.size() + egui::vec2(8.0, 4.0));
                        ui.painter().rect_filled(r, 3.0, egui::Color32::from_black_alpha(200));
                        ui.painter().galley(r.min + egui::vec2(4.0, 2.0), g, egui::Color32::WHITE);
                    }
                    let tx = img_rect.right() + 10.0;
                    let w = rect.right() - tx - 6.0;
                    let title = ui.painter().layout(v.title.clone(), egui::FontId::proportional(16.0), ui.visuals().strong_text_color(), w);
                    let th = title.size().y.min(40.0);
                    ui.painter().galley(egui::pos2(tx, rect.top() + 6.0), title, ui.visuals().strong_text_color());
                    ui.painter().text(egui::pos2(tx, rect.top() + 12.0 + th), egui::Align2::LEFT_TOP,
                        format!("{} · {}", v.channel, v.views), egui::FontId::proportional(13.0), egui::Color32::GRAY);
                    if resp.clicked() {
                        to_play = Some(format!("https://www.youtube.com/watch?v={}", v.id));
                    }
                }
            });
        });
        if let Some(u) = to_play { self.play(&u, ctx); }
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 640.0]).with_title("LiteTube"),
        vsync: true,
        ..Default::default()
    };
    eframe::run_native("LiteTube", opts, Box::new(|cc| {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        Ok(Box::new(App::new()))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_innertube() {
        let j: serde_json::Value = serde_json::from_str(r#"{"contents":{"a":[{"itemSectionRenderer":{"contents":[
        {"videoRenderer":{"videoId":"abc","title":{"runs":[{"text":"Hola"}]},"ownerText":{"runs":[{"text":"Canal"}]},
        "lengthText":{"simpleText":"3:21"},"viewCountText":{"simpleText":"1,2 M de vistas"}}},
        {"adSlotRenderer":{}}]}}]}}"#).unwrap();
        let mut v = vec![];
        collect_videos(&j, &mut v);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].id.as_str(), v[0].title.as_str(), v[0].duration.as_str()), ("abc", "Hola", "3:21"));
    }
}

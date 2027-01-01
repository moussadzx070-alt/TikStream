use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};

const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Kind { Screen, Window, Camera, Image, Text }

#[derive(Clone, Serialize, Deserialize)]
pub struct Source {
    pub kind: Kind,
    pub value: String,
    pub visible: bool,
    pub rect: [f32; 4],
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Scene { pub name: String, pub sources: Vec<Source> }

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub scenes: Vec<Scene>,
    pub portrait: bool,
    pub fps: u32,
    pub bitrate: u32,
    pub encoder: String,
    pub mic: String,
    pub desktop_audio: String,
    pub mic_vol: f32,
    pub desktop_vol: f32,
}

impl Default for Project {
    fn default() -> Self {
        let screen = Source { kind: Kind::Screen, value: String::new(), visible: true, rect: [0.0, 0.25, 1.0, 0.4] };
        Self {
            scenes: vec![Scene { name: "Scene 1".into(), sources: vec![screen] }],
            portrait: true, fps: 30, bitrate: 4000, encoder: "libx264".into(),
            mic: String::new(), desktop_audio: String::new(), mic_vol: 1.0, desktop_vol: 0.8,
        }
    }
}

impl Project {
    pub fn size(&self) -> (u32, u32) {
        if self.portrait { (1080, 1920) } else { (1920, 1080) }
    }
}

pub fn ffmpeg() -> Command {
    let local = std::env::current_exe().ok().map(|p| p.with_file_name("ffmpeg.exe"));
    let mut c = match local {
        Some(p) if p.exists() => Command::new(p),
        _ => Command::new("ffmpeg"),
    };
    c.creation_flags(NO_WINDOW);
    c
}

pub fn devices() -> (Vec<String>, Vec<String>) {
    let (mut video, mut audio) = (Vec::new(), Vec::new());
    if let Ok(o) = ffmpeg().args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]).output() {
        for line in String::from_utf8_lossy(&o.stderr).lines() {
            if let Some(name) = line.split('"').nth(1) {
                if line.contains("(video)") { video.push(name.to_string()) }
                if line.contains("(audio)") { audio.push(name.to_string()) }
            }
        }
    }
    (video, audio)
}

pub fn start(p: &Project, scene: usize, output: &str) -> Result<Child, String> {
    let (w, h) = p.size();
    let fps = p.fps.to_string();
    let mut args: Vec<String> = Vec::new();
    let mut add = |a: &[&str]| args.extend(a.iter().map(|s| s.to_string()));
    add(&["-hide_banner", "-y", "-re", "-f", "lavfi", "-i", &format!("color=black:s={w}x{h}:r={fps}")]);
    let mut filters = Vec::new();
    let mut last = "0:v".to_string();
    let mut input = 1;
    for (i, s) in p.scenes[scene].sources.iter().enumerate().filter(|(_, s)| s.visible) {
        let x = (s.rect[0] * w as f32) as i32;
        let y = (s.rect[1] * h as f32) as i32;
        let sw = ((s.rect[2] * w as f32) as u32).max(16);
        let sh = ((s.rect[3] * h as f32) as u32).max(16);
        let out = format!("v{i}");
        if s.kind == Kind::Text {
            let file = std::env::temp_dir().join(format!("tikstream_{i}.txt"));
            std::fs::write(&file, &s.value).map_err(|e| e.to_string())?;
            let file = file.to_string_lossy().replace('\\', "/").replace(':', "\\:");
            filters.push(format!("[{last}]drawtext=fontfile='C\\:/Windows/Fonts/arial.ttf':textfile='{file}':fontcolor=white:fontsize={}:x={x}:y={y}[{out}]", sh / 2));
        } else {
            if s.value.is_empty() && s.kind != Kind::Screen {
                return Err(format!("{:?} source is empty", s.kind));
            }
            match s.kind {
                Kind::Screen => add(&["-f", "gdigrab", "-framerate", &fps, "-i", "desktop"]),
                Kind::Window => add(&["-f", "gdigrab", "-framerate", &fps, "-i", &format!("title={}", s.value)]),
                Kind::Camera => add(&["-f", "dshow", "-rtbufsize", "256M", "-i", &format!("video={}", s.value)]),
                _ => add(&["-loop", "1", "-framerate", &fps, "-i", &s.value]),
            }
            filters.push(format!("[{input}:v]scale={sw}:{sh}:force_original_aspect_ratio=decrease[s{i}]"));
            filters.push(format!("[{last}][s{i}]overlay={x}+({sw}-overlay_w)/2:{y}+({sh}-overlay_h)/2[{out}]"));
            input += 1;
        }
        last = out;
    }
    filters.push(format!("[{last}]format=yuv420p[v]"));
    let mut mixes = Vec::new();
    for (name, vol) in [(&p.mic, p.mic_vol), (&p.desktop_audio, p.desktop_vol)] {
        if name.is_empty() { continue; }
        add(&["-f", "dshow", "-i", &format!("audio={name}")]);
        filters.push(format!("[{input}:a]volume={vol}[a{input}]"));
        mixes.push(format!("[a{input}]"));
        input += 1;
    }
    let audio_map = if mixes.is_empty() {
        add(&["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo"]);
        format!("{input}:a")
    } else {
        filters.push(format!("{}amix=inputs={}[a]", mixes.concat(), mixes.len()));
        "[a]".to_string()
    };
    let rate = format!("{}k", p.bitrate);
    add(&["-filter_complex", &filters.join(";"), "-map", "[v]", "-map", &audio_map,
        "-c:v", &p.encoder, "-b:v", &rate, "-maxrate", &rate, "-bufsize", &format!("{}k", p.bitrate * 2),
        "-g", &(p.fps * 2).to_string(), "-c:a", "aac", "-b:a", "160k", "-ar", "48000"]);
    if p.encoder == "libx264" { add(&["-preset", "veryfast"]); }
    if output.starts_with("rtmp") { add(&["-f", "flv"]); }
    add(&[output]);
    let log = std::fs::File::create("ffmpeg.log").map_err(|e| e.to_string())?;
    ffmpeg().args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(log)
        .spawn().map_err(|e| format!("ffmpeg: {e}"))
}

pub fn stop(mut child: Child) {
    if let Some(mut i) = child.stdin.take() { let _ = i.write_all(b"q"); }
    for _ in 0..30 {
        if matches!(child.try_wait(), Ok(Some(_))) { return; }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = child.kill();
}

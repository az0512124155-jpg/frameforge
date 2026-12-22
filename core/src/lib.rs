pub mod ai;
pub mod colab;
pub mod produce;

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub type Res<T> = Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Gpt,
    Opencode,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Model {
    pub provider: Provider,
    pub model: String,
    pub effort: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The primary model does everything.
    Solo,
    /// The helper improves the plan, writes the sound and reviews the frames.
    Collab,
    /// The helper only reviews the frames.
    Assist,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderOn {
    /// Colab first, this computer when Colab is not available.
    Colab,
    Local,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub primary: Model,
    pub helper: Model,
    pub mode: Mode,
    pub research: bool,
    pub research_model: String,
    pub render_on: RenderOn,
    pub samples: u32,
    pub review_rounds: u32,
}

impl Default for Settings {
    fn default() -> Self {
        let m = |provider, model: &str, effort: &str| Model { provider, model: model.into(), effort: effort.into() };
        Settings {
            primary: m(Provider::Claude, "claude-opus-5-6", "medium"),
            helper: m(Provider::Gpt, "gpt-6.3-astra", "medium"),
            mode: Mode::Collab,
            research: true,
            research_model: "opencode/deepseek-v4.1-flash-free".into(),
            render_on: RenderOn::Colab,
            samples: 96,
            review_rounds: 2,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub stage: &'static str,
    pub message: String,
    pub progress: Option<f32>,
    pub file: Option<String>,
}

pub struct Ctx {
    pub dir: PathBuf,
    pub settings: Settings,
    pub cancel: Arc<AtomicBool>,
    pub emit: Box<dyn Fn(Event) + Send + Sync>,
}

impl Ctx {
    pub fn log(&self, stage: &'static str, message: impl Into<String>) {
        (self.emit)(Event { stage, message: message.into(), progress: None, file: None });
    }
    pub fn progress(&self, stage: &'static str, message: impl Into<String>, p: f32) {
        (self.emit)(Event { stage, message: message.into(), progress: Some(p), file: None });
    }
    pub fn show(&self, stage: &'static str, message: impl Into<String>, file: &Path) {
        (self.emit)(Event { stage, message: message.into(), progress: None, file: Some(file.display().to_string()) });
    }
    pub fn alive(&self) -> Res<()> {
        if self.cancel.load(Ordering::Relaxed) { Err("ההפקה בוטלה".into()) } else { Ok(()) }
    }
}

/// Rust only resolves `.exe` by itself; npm tools are installed as `.cmd`.
pub fn which(name: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &["exe", "cmd"] } else { &[""] };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|d| exts.iter().map(move |e| d.join(name).with_extension(e)))
        .find(|p| p.is_file())
}

pub fn blender() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("ProgramFiles")?).join("Blender Foundation");
    let mut found: Vec<((u32, u32), PathBuf)> = std::fs::read_dir(root).ok()?.flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (a, b) = name.strip_prefix("Blender ")?.split_once('.')?;
            Some(((a.parse().ok()?, b.parse().ok()?), e.path().join("blender.exe")))
        })
        .filter(|(v, p)| v.0 >= 5 && p.is_file())
        .collect();
    found.sort();
    found.pop().map(|x| x.1).or_else(|| which("blender"))
}

pub fn command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// npm tools run as cmd -> node, so the whole tree has to go.
pub fn kill_tree(child: &mut Child) {
    if cfg!(windows) {
        let _ = command(Path::new("taskkill")).args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn tail(s: &str, n: usize) -> String {
    let skip = s.chars().count().saturating_sub(n);
    s.chars().skip(skip).collect()
}

pub struct Output {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a process with cancellation and a timeout, handing over each stdout line as it arrives.
pub fn run(ctx: &Ctx, mut cmd: Command, input: &str, minutes: u64, mut on_line: impl FnMut(&str)) -> Res<Output> {
    ctx.alive()?;
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_owned();
    std::thread::spawn(move || { let _ = stdin.write_all(input.as_bytes()); });
    let mut err_pipe = child.stderr.take().unwrap();
    let err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = err_pipe.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    let rx = lines(child.stdout.take().unwrap());
    let end = Instant::now() + Duration::from_secs(minutes * 60);
    let mut stdout = String::new();
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(l) => { on_line(&l); stdout.push_str(&l); stdout.push('\n'); }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if let Err(e) = ctx.alive() { kill_tree(&mut child); return Err(e); }
        if Instant::now() > end { kill_tree(&mut child); return Err(format!("{name}: עבר הזמן המוקצב ({minutes} דקות)")); }
    }
    let ok = child.wait().map_err(|e| e.to_string())?.success();
    Ok(Output { ok, stdout, stderr: err.join().unwrap_or_default() })
}

pub fn lines(pipe: impl Read + Send + 'static) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut r = BufReader::new(pipe);
        let mut b = Vec::new();
        while matches!(r.read_until(b'\n', &mut b), Ok(n) if n > 0) {
            if tx.send(String::from_utf8_lossy(&b).trim_end().to_owned()).is_err() { break; }
            b.clear();
        }
    });
    rx
}

#[derive(Serialize)]
pub struct Tool {
    pub name: &'static str,
    pub path: Option<String>,
}

pub fn tools() -> Vec<Tool> {
    let p = |x: Option<PathBuf>| x.map(|p| p.display().to_string());
    vec![
        Tool { name: "Claude Code", path: p(which("claude")) },
        Tool { name: "Codex", path: p(which("codex")) },
        Tool { name: "OpenCode", path: p(which("opencode")) },
        Tool { name: "Blender", path: p(blender()) },
        Tool { name: "FFmpeg", path: p(which("ffmpeg")) },
        Tool { name: "uv (Colab)", path: p(which("uv")) },
    ]
}

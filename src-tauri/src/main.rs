#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use frameforge_core::{command, produce, tools, which, Ctx, Settings, Tool};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};

type Res<T> = Result<T, String>;

/// The cancel flag of the work that is running now, if any.
#[derive(Default)]
struct Current(Mutex<Option<Arc<AtomicBool>>>);

fn settings_file(app: &AppHandle) -> Res<PathBuf> {
    let d = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d.join("settings.json"))
}

fn root(app: &AppHandle) -> Res<PathBuf> {
    Ok(app.path().video_dir().map_err(|e| e.to_string())?.join("FrameForge"))
}

#[tauri::command]
fn get_settings(app: AppHandle) -> Settings {
    settings_file(&app).ok().and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> Res<()> {
    std::fs::write(settings_file(&app)?, serde_json::to_string_pretty(&settings).unwrap()).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_tools() -> Vec<Tool> {
    tools()
}

#[tauri::command]
async fn opencode_models() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(|| {
        let out = which("opencode").and_then(|p| command(&p).arg("models").output().ok());
        out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_owned()).filter(|l| l.contains('/')).collect())
            .unwrap_or_default()
    }).await.unwrap_or_default()
}

#[tauri::command]
fn new_project(app: AppHandle) -> Res<String> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let d = root(&app)?.join(format!("film-{secs}"));
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d.display().to_string())
}

/// Finished films, newest first.
#[tauri::command]
fn library(app: AppHandle) -> Res<Vec<Value>> {
    let Ok(entries) = std::fs::read_dir(root(&app)?) else { return Ok(vec![]) };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|d| d.join("film.mp4").is_file()).collect();
    dirs.sort();
    Ok(dirs.iter().rev().filter_map(|d| {
        let poster = Some(d.join("poster.jpg")).filter(|p| p.is_file());
        Some(json!({"dir": d, "film": d.join("film.mp4"), "poster": poster, "plan": read_plan(d).ok()?}))
    }).collect())
}

fn read_plan(dir: &Path) -> Res<Value> {
    let s = std::fs::read_to_string(dir.join("plan.json")).map_err(|e| e.to_string())?;
    serde_json::from_str(&s).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_plan(app: AppHandle, dir: String) -> Res<Value> {
    let dir = PathBuf::from(dir);
    if !dir.starts_with(root(&app)?) { return Err("תיקיית פרויקט לא חוקית".into()); }
    read_plan(&dir)
}

async fn work<T: Send + 'static>(app: AppHandle, dir: String, f: impl FnOnce(&Ctx) -> Res<T> + Send + 'static) -> Res<T> {
    let dir = PathBuf::from(dir);
    if !dir.starts_with(root(&app)?) { return Err("תיקיית פרויקט לא חוקית".into()); }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let state = app.state::<Current>();
        let mut current = state.0.lock().unwrap();
        if current.is_some() { return Err("כבר מתבצעת עבודה".into()); }
        *current = Some(cancel.clone());
    }
    let (settings, handle) = (get_settings(app.clone()), app.clone());
    let done = tauri::async_runtime::spawn_blocking(move || {
        f(&Ctx { dir, settings, cancel, emit: Box::new(move |e| { let _ = handle.emit("progress", e); }) })
    }).await;
    *app.state::<Current>().0.lock().unwrap() = None;
    done.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn analyze(app: AppHandle, dir: String, reference: String) -> Res<()> {
    work(app, dir, move |c| produce::analyze(c, Path::new(&reference))).await
}

#[tauri::command]
async fn questions(app: AppHandle, dir: String, brief: String, answers: Vec<produce::Answer>, round: u32) -> Res<Vec<produce::Question>> {
    work(app, dir, move |c| produce::questions(c, &brief, &answers, round)).await
}

#[tauri::command]
async fn make_film(app: AppHandle, dir: String, brief: String, answers: Vec<produce::Answer>) -> Res<String> {
    work(app, dir, move |c| produce::produce(c, &brief, &answers).map(|p| p.display().to_string())).await
}

#[tauri::command]
fn cancel(current: State<Current>) {
    if let Some(c) = &*current.0.lock().unwrap() { c.store(true, Ordering::Relaxed); }
}

#[tauri::command]
fn open_folder(app: AppHandle, dir: String) -> Res<()> {
    let dir = PathBuf::from(dir);
    if !dir.starts_with(root(&app)?) || !dir.is_dir() { return Err("התיקייה לא נמצאה".into()); }
    command(Path::new("explorer")).arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Current::default())
        .invoke_handler(tauri::generate_handler![get_settings, save_settings, list_tools, opencode_models, new_project,
            library, get_plan, analyze, questions, make_film, cancel, open_folder])
        .on_window_event(|w, e| {
            // Closing the window must not leave Blender or a model running.
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                let state = w.state::<Current>();
                let running = state.0.lock().unwrap().clone();
                if let Some(c) = running {
                    api.prevent_close();
                    c.store(true, Ordering::Relaxed);
                    let w = w.clone();
                    std::thread::spawn(move || {
                        for _ in 0..50 {
                            std::thread::sleep(std::time::Duration::from_millis(200));
                            if w.state::<Current>().0.lock().unwrap().is_none() { break; }
                        }
                        let _ = w.destroy();
                    });
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running FrameForge");
}

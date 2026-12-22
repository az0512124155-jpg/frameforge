//! Headless runner: frameforge-cli <project dir> <settings.json | -> <brief>
use frameforge_core::{produce, Ctx, Settings};
use std::sync::{atomic::AtomicBool, Arc};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let [_, dir, settings, brief] = a.as_slice() else {
        eprintln!("usage: frameforge-cli <project dir> <settings.json | -> <brief>");
        std::process::exit(2)
    };
    let settings: Settings = if settings == "-" { Settings::default() } else {
        serde_json::from_str(&std::fs::read_to_string(settings).expect("read settings")).expect("parse settings")
    };
    std::fs::create_dir_all(dir).expect("create project dir");
    let ctx = Ctx {
        dir: std::fs::canonicalize(dir).map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").into()).expect("project dir"),
        settings,
        cancel: Arc::new(AtomicBool::new(false)),
        emit: Box::new(|e| println!("[{}] {}{}", e.stage, e.message, e.file.map(|f| format!(" -> {f}")).unwrap_or_default())),
    };
    match produce::produce(&ctx, brief, &[]) {
        Ok(f) => println!("{}", f.display()),
        Err(e) => { eprintln!("{e}"); std::process::exit(1) }
    }
}

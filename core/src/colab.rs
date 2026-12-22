//! Client for Google's open-source colab-mcp. The render runs in the background on the
//! Colab machine and is polled, so no single tool call stays open for long.
use crate::{command, kill_tree, lines, tail, which, Ctx, Res};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const SERVER: &str = "colab-mcp @ git+https://github.com/googlecolab/colab-mcp@b9ab3899e0f1fa493390b1fd6d54aa2e464ecdf1";
const NOTEBOOK: &str = "/github/az0512124155-jpg/frameforge/blob/main/colab/render.ipynb";
const BLENDER: &str = "https://download.blender.org/release/Blender5.1/blender-5.1.2-linux-x64.tar.xz";
const CHUNK: usize = 1_000_000;

struct Mcp<'a> {
    ctx: &'a Ctx,
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
    id: u64,
}

impl Drop for Mcp<'_> {
    fn drop(&mut self) {
        kill_tree(&mut self.child);
    }
}

impl<'a> Mcp<'a> {
    fn start(ctx: &'a Ctx, launcher: &Path) -> Res<Self> {
        let uv = which("uv").ok_or("uv לא מותקן, והוא נדרש לחיבור ל-Colab")?;
        let mut child = command(&uv).args(["run", "--no-project", "--python", "3.13", "--with", SERVER, "python"])
            .arg(launcher).arg(NOTEBOOK)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
        let stdin = child.stdin.take().unwrap();
        let rx = lines(child.stdout.take().unwrap());
        let mut m = Mcp { ctx, child, stdin, rx, id: 0 };
        m.request("initialize", json!({"protocolVersion":"2025-06-18","capabilities":{},
            "clientInfo":{"name":"frameforge","version":"0.1.0"}}), 180)?;
        m.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(m)
    }

    fn send(&mut self, v: &Value) -> Res<()> {
        writeln!(self.stdin, "{v}").and_then(|_| self.stdin.flush()).map_err(|e| format!("Colab MCP: {e}"))
    }

    fn request(&mut self, method: &str, params: Value, secs: u64) -> Res<Value> {
        self.id += 1;
        let id = self.id;
        self.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            self.ctx.alive()?;
            match self.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(l) => {
                    let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
                    if v["id"] != id || v.get("method").is_some() { continue }
                    if !v["error"].is_null() { return Err(format!("Colab: {}", v["error"]["message"])); }
                    return Ok(v["result"].clone());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("שרת ה-MCP של Colab נסגר".into()),
            }
        }
        Err(format!("Colab לא ענה תוך {secs} שניות"))
    }

    fn call(&mut self, tool: &str, args: Value, secs: u64) -> Res<String> {
        let r = self.request("tools/call", json!({"name":tool,"arguments":args}), secs)?;
        let text = r["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n");
        if r["isError"] == true { Err(format!("Colab {tool}: {}", tail(&text, 300))) } else { Ok(text) }
    }

    /// Runs Python on the Colab machine and returns the cell's raw output.
    fn python(&mut self, code: &str, secs: u64) -> Res<String> {
        let added = self.call("add_code_cell", json!({"code":code,"cellIndex":1,"language":"python"}), 60)?;
        let id = serde_json::from_str::<Value>(&added).ok().and_then(|v| cell_id(&v))
            .ok_or_else(|| format!("Colab לא החזיר מזהה תא: {}", tail(&added, 200)))?;
        let out = self.call("run_code_cell", json!({"cellId":id}), secs);
        let _ = self.call("delete_cell", json!({"cellId":id}), 30);
        out
    }
}

fn cell_id(v: &Value) -> Option<String> {
    match v {
        Value::Object(o) => o.iter().find_map(|(k, v)| match v {
            Value::String(s) if k.to_lowercase().replace('_', "").ends_with("cellid") => Some(s.clone()),
            _ => cell_id(v),
        }),
        Value::Array(a) => a.iter().find_map(cell_id),
        _ => None,
    }
}

/// Text between markers. Payloads are base64 because the reply may be JSON-escaped. The markers are assembled at run time, so the cell's own source never matches.
fn marked(out: &str) -> Option<&str> {
    out.split_once("<<FF:")?.1.split_once(":FF>>").map(|x| x.0)
}

pub fn render(ctx: &Ctx, engine: &Path, job: &Value, out: &Path) -> Res<()> {
    ctx.log("render", "פותח את Colab בדפדפן. אם מופיעה בקשה, התחבר לגוגל, אשר חיבור לרשת המקומית ולחץ Run anyway");
    let mut m = Mcp::start(ctx, &engine.join("colab_launch.py"))?;
    if !m.call("open_colab_browser_connection", json!({}), 170)?.contains("true") {
        return Err("לא נוצר חיבור ללשונית של Colab".into());
    }
    let tools = m.request("tools/list", json!({}), 30)?.to_string();
    if !tools.contains("\"add_code_cell\"") || !tools.contains("\"run_code_cell\"") {
        return Err("Colab לא חשף את כלי המחברת".into());
    }
    let gpu = m.python("import subprocess\nprint('<<'+'FF:'+subprocess.run('nvidia-smi --query-gpu=name --format=csv,noheader || true',shell=True,capture_output=True,text=True).stdout.strip()+':FF'+'>>')", 180)?;
    let gpu = marked(&gpu).unwrap_or_default().to_owned();
    if gpu.is_empty() { return Err("Colab לא הקצה GPU".into()); }
    ctx.log("render", format!("Colab מחובר: {gpu}"));

    let mut job = job.clone();
    job["scene"] = "/content/ff/scene.py".into();
    job["out"] = "/content/ff/frames".into();
    let read = |p: &Path| std::fs::read(p).map_err(|e| e.to_string());
    let files = json!({
        "render.py": B64.encode(read(&engine.join("render.py"))?), "guard.py": B64.encode(read(&engine.join("guard.py"))?),
        "scene.py": B64.encode(read(&ctx.dir.join("scene.py"))?), "job.json": B64.encode(job.to_string()),
    });
    let sh = format!("set -e\ncd /content/ff\napt-get -qq update\napt-get -qq install -y libxi6 libxxf86vm1 libxfixes3 libxrender1 libgl1 libegl1 libxkbcommon0 libsm6 libice6 ffmpeg\n\
        [ -x /content/blender/blender ] || {{ mkdir -p /content/blender; curl -fsSL {BLENDER} | tar xJ -C /content/blender --strip-components=1; }}\n\
        /content/blender/blender -b --factory-startup --python-exit-code 1 --python render.py -- job.json\n\
        ffmpeg -y -v error -framerate {} -i frames/%05d.png -c:v libx264 -crf 10 -pix_fmt yuv420p out.mp4\ntouch DONE\n", job["fps"]);
    m.python(&format!("import base64,json,os,shutil,subprocess\nshutil.rmtree('/content/ff',ignore_errors=True)\nos.makedirs('/content/ff')\n\
        for k,v in json.loads('''{files}''').items(): open('/content/ff/'+k,'wb').write(base64.b64decode(v))\n\
        open('/content/ff/run.sh','wb').write(base64.b64decode('{}'))\n\
        subprocess.Popen('bash run.sh > log.txt 2>&1 || touch FAIL',shell=True,cwd='/content/ff',start_new_session=True)", B64.encode(sh)), 120)?;

    let total = job["frames"].as_u64().unwrap_or(1);
    let (mut last, mut moved) = (0, Instant::now());
    let size: usize = loop {
        for _ in 0..50 { ctx.alive()?; std::thread::sleep(Duration::from_millis(200)); }
        let s = m.python("import os,json,glob,base64\nd='/content/ff/'\nprint('<<'+'FF:'+base64.b64encode(json.dumps({'n':len([f for f in glob.glob(d+'frames/*.png') if 'part' not in f]),'done':os.path.getsize(d+'out.mp4') if os.path.exists(d+'DONE') else 0,'fail':open(d+'log.txt').read()[-500:] if os.path.exists(d+'FAIL') else ''}).encode()).decode()+':FF'+'>>')", 90)?;
        let v: Value = marked(&s).and_then(|t| B64.decode(t).ok()).and_then(|t| serde_json::from_slice(&t).ok()).ok_or("Colab החזיר מצב לא קריא")?;
        if let Some(e) = v["fail"].as_str().filter(|e| !e.is_empty()) { return Err(format!("הרינדור ב-Colab נכשל: {e}")); }
        let n = v["n"].as_u64().unwrap_or(0);
        if n > last { last = n; moved = Instant::now(); }
        if moved.elapsed() > Duration::from_secs(15 * 60) { return Err("הרינדור ב-Colab נתקע".into()); }
        ctx.progress("render", format!("Colab: פריים {n} מתוך {total}"), n as f32 / total as f32);
        if let Some(n) = v["done"].as_u64().filter(|n| *n > 0) { break n as usize; }
    };
    let mut data = Vec::with_capacity(size);
    while data.len() < size {
        let s = m.python(&format!("import base64\nf=open('/content/ff/out.mp4','rb');f.seek({})\nprint('<<'+'FF:'+base64.b64encode(f.read({CHUNK})).decode()+':FF'+'>>')", data.len()), 120)?;
        let part = marked(&s).and_then(|t| B64.decode(t).ok()).filter(|p| !p.is_empty()).ok_or("הורדת הסרטון מ-Colab נקטעה")?;
        data.extend(part);
        ctx.progress("render", "מוריד את הרינדור מ-Colab", data.len() as f32 / size as f32);
    }
    if data.len() != size { return Err("גודל הסרטון מ-Colab לא תואם".into()); }
    std::fs::write(out, data).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_colab_replies() {
        assert_eq!(cell_id(&json!({"result":[{"newCellId":"abc"}]})).as_deref(), Some("abc"));
        assert_eq!(cell_id(&json!({"cell_id":"x"})).as_deref(), Some("x"));
        assert_eq!(cell_id(&json!({"ok":true})), None);
        assert_eq!(marked(r#"{"code":"print('<<'+'FF:'+x)","out":"<<FF:T4:FF>>\n"}"#), Some("T4"));
    }
}

use crate::{command, run, tail, which, Ctx, Model, Provider, Res};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn tool(name: &str) -> Res<PathBuf> {
    which(name).ok_or_else(|| format!("{name} לא מותקן או לא נמצא ב-PATH"))
}

/// One question, one answer. Models get no tools except reading the attached images.
pub fn ask(ctx: &Ctx, m: &Model, system: &str, prompt: &str, images: &[&Path]) -> Res<String> {
    match m.provider {
        Provider::Claude => claude(ctx, m, system, prompt, images),
        Provider::Gpt => codex(ctx, m, system, prompt, images),
        Provider::Opencode => opencode(ctx, &m.model, &format!("{system}\n\n{prompt}")),
    }
}

/// Asks the first model and falls back to the second, telling the user why.
pub fn ask_or(ctx: &Ctx, first: &Model, second: &Model, system: &str, prompt: &str, images: &[&Path]) -> Res<String> {
    ask(ctx, first, system, prompt, images).or_else(|e| {
        ctx.alive()?;
        ctx.log("ai", format!("{} לא זמין ({}). ממשיך עם {}", first.model, tail(&e, 200), second.model));
        ask(ctx, second, system, prompt, images)
    })
}

fn claude(ctx: &Ctx, m: &Model, system: &str, prompt: &str, images: &[&Path]) -> Res<String> {
    let mut c = command(&tool("claude")?);
    c.current_dir(&ctx.dir).args(["-p", "--model", &m.model, "--effort", &m.effort, "--system-prompt", system,
        "--strict-mcp-config", "--setting-sources", "", "--no-session-persistence", "--output-format", "json"]);
    let mut text = prompt.to_owned();
    if images.is_empty() {
        c.args(["--tools", ""]);
    } else {
        c.args(["--tools", "Read", "--allowedTools", "Read"]);
        for i in images {
            text = format!("First read the image {}\n{text}", i.display());
        }
    }
    let o = run(ctx, c, &text, 25, |_| {})?;
    let v: Value = o.stdout.lines().rev().find_map(|l| serde_json::from_str(l).ok())
        .ok_or_else(|| format!("Claude: {}", tail(&(o.stdout + &o.stderr), 400)))?;
    let answer = v["result"].as_str().unwrap_or_default().to_owned();
    if v["is_error"] == true || answer.is_empty() { Err(format!("Claude: {answer} {}", v["subtype"])) } else { Ok(answer) }
}

fn codex(ctx: &Ctx, m: &Model, system: &str, prompt: &str, images: &[&Path]) -> Res<String> {
    let mut c = command(&tool("codex")?);
    c.current_dir(&ctx.dir).arg("exec");
    for i in images {
        c.arg("-i").arg(i);
    }
    c.args(["-m", &m.model, "-c", &format!("model_reasoning_effort={}", m.effort), "--skip-git-repo-check",
        "--ephemeral", "--ignore-user-config", "-s", "read-only", "--json", "-"]);
    let o = run(ctx, c, &format!("{system}\n\nAnswer directly without running commands.\n\n{prompt}"), 25, |_| {})?;
    let (mut answer, mut error) = (String::new(), String::new());
    for v in o.stdout.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        match v["type"].as_str() {
            Some("item.completed") if v["item"]["type"] == "agent_message" => answer = v["item"]["text"].as_str().unwrap_or_default().into(),
            Some("turn.failed") => error = v["error"]["message"].as_str().unwrap_or_default().into(),
            _ => {}
        }
    }
    if !error.is_empty() || answer.is_empty() {
        return Err(format!("GPT: {}", if error.is_empty() { tail(&o.stderr, 400) } else { error }));
    }
    Ok(answer)
}

pub fn opencode(ctx: &Ctx, model: &str, prompt: &str) -> Res<String> {
    let mut c = command(&tool("opencode")?);
    c.current_dir(&ctx.dir).args(["run", "-m", model, "--format", "json"]);
    let o = run(ctx, c, prompt, 6, |_| {})?;
    let answer: String = o.stdout.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["type"] == "text").filter_map(|v| v["part"]["text"].as_str().map(String::from)).collect();
    if answer.is_empty() { Err(format!("OpenCode: {}", tail(&(o.stdout + &o.stderr), 400))) } else { Ok(answer) }
}

pub fn json(text: &str) -> Res<Value> {
    let bad = || format!("המודל לא החזיר JSON תקין: {}", tail(text, 200));
    let (a, b) = (text.find('{').ok_or_else(bad)?, text.rfind('}').ok_or_else(bad)?);
    serde_json::from_str(text.get(a..=b).ok_or_else(bad)?).map_err(|_| bad())
}

/// The file itself, also when the model wrapped it in a markdown fence.
pub fn code(text: &str) -> String {
    match text.split_once("```") {
        Some((_, rest)) => {
            let body = rest.split_once('\n').map_or(rest, |x| x.1);
            body.rsplit_once("```").map_or(body, |x| x.0).trim().to_owned() + "\n"
        }
        None => text.trim().to_owned() + "\n",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_model_replies() {
        assert_eq!(json("Sure:\n```json\n{\"a\":{\"b\":1}}\n```").unwrap()["a"]["b"], 1);
        assert!(json("no json").is_err());
        assert!(json("} {").is_err());
        assert_eq!(code("Here\n```python\nimport bpy\n```\nDone"), "import bpy\n");
        assert_eq!(code("import bpy"), "import bpy\n");
    }
}
